//! 下载任务服务：任务表为本地记录，gopeed 负责实际下载。
//! 保留现有状态映射、进度算法、UC 直链刷新和完成后登记语义。

mod store;
mod sync;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, Transaction};
use serde_json::{json, Value};

use crate::backend::config::{task_staging_dir, Paths, Storage, OFFLINE_DIR_NAME};
use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::files;
use crate::backend::gopeed::{GopeedEvent, GopeedManager, GopeedRequestError};
use crate::backend::models::{DownloadConfigDto, TaskDto};
use crate::backend::settings::{self, DownloadConfigPatch};
use crate::backend::update_gate::UpdateGate;
use crate::backend::util::{basename_of, norm_path, now_ms, random_u64};

use store::TaskRow;
use sync::SpeedTracker;

#[derive(Debug, Clone)]
pub struct CreateTaskParams {
    pub source: String,
    pub url: Option<String>,
    pub torrent_id: Option<i64>,
    pub torrent_name: Option<String>,
    pub filename: Option<String>,
    pub headers: Option<Value>,
    pub uc: Option<Value>,
    pub cloud: Option<Value>,
    pub connections: Option<i64>,
    pub destination_id: Option<i64>,
}

pub struct TaskService {
    pub db: Arc<Mutex<Connection>>,
    pub storage: Storage,
    pub data_dir: PathBuf,
    pub gopeed: Arc<GopeedManager>,
    pub client: reqwest::Client,
    speed_tracker: SpeedTracker,
    mutation_lock: tokio::sync::Mutex<()>,
    poll_interval: Duration,
    update_gate: UpdateGate,
}

impl std::fmt::Debug for TaskService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskService")
            .field("storage", &self.storage.get())
            .field("poll_interval", &self.poll_interval)
            .finish()
    }
}

impl TaskService {
    pub fn new(
        db: Arc<Mutex<Connection>>,
        storage: Storage,
        data_dir: PathBuf,
        gopeed: Arc<GopeedManager>,
        client: reqwest::Client,
        poll_interval: Duration,
        update_gate: UpdateGate,
    ) -> Arc<Self> {
        Arc::new(TaskService {
            db,
            storage,
            data_dir,
            gopeed,
            client,
            speed_tracker: SpeedTracker::default(),
            mutation_lock: tokio::sync::Mutex::new(()),
            poll_interval,
            update_gate,
        })
    }

    /// 启动 gopeed 重启事件监听和 2 秒轮询。无 queued/running 任务时不请求 gopeed。
    pub fn spawn_loops(self: &Arc<Self>) {
        let event_service = Arc::clone(self);
        let mut events = self.gopeed.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(GopeedEvent::Started) => {
                        let _guard = event_service.update_gate.enter_when_available().await;
                        event_service.on_started().await;
                    }
                    Ok(GopeedEvent::Exited { .. }) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let poll_service = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(poll_service.poll_interval);
            // 第一次回调在一个完整间隔之后。
            interval.tick().await;
            loop {
                interval.tick().await;
                let Ok(_guard) = poll_service.update_gate.enter() else {
                    continue;
                };
                if !poll_service.has_sync_work() || !poll_service.gopeed.ready() {
                    continue;
                }
                if let Err(error) = poll_service.sync_from_gopeed().await {
                    eprintln!("[folder-drive] 下载任务同步失败: {error}");
                }
            }
        });
    }

    async fn on_started(&self) {
        let _guard = self.mutation_lock.lock().await;
        self.resume_interrupted().await;
        if let Err(error) = self.apply_config_to_gopeed().await {
            eprintln!("[folder-drive] 应用下载配置失败: {error}");
        }
    }

    /// 读取下载参数（存 settings，重启后保留）。
    pub fn get_config(&self) -> ApiResult<DownloadConfigDto> {
        let db = lock_db(&self.db)?;
        settings::get_download_config(&db)
    }

    pub async fn set_config(&self, patch: DownloadConfigPatch) -> ApiResult<DownloadConfigDto> {
        let _guard = self.mutation_lock.lock().await;
        let updated = {
            let db = lock_db(&self.db)?;
            settings::save_download_config(&db, &patch)?
        };
        self.apply_config_to_gopeed().await.map_err(|error| {
            ApiError::internal(format!("配置已保存，但应用到下载引擎失败: {error}"))
        })?;
        Ok(updated)
    }

    async fn apply_config_to_gopeed(&self) -> Result<(), String> {
        if !self.gopeed.ready() {
            return Ok(());
        }
        let cfg = self.gopeed.get_config().await?;
        let max_running = self.get_config().map_err(|err| err.message)?.max_running;
        let current = cfg.get("maxRunning").and_then(Value::as_i64).unwrap_or(0);
        if current != max_running {
            let mut next = cfg;
            if let Some(obj) = next.as_object_mut() {
                obj.insert("maxRunning".to_string(), json!(max_running));
            }
            self.gopeed.put_config(next).await?;
        }
        Ok(())
    }

    async fn resume_interrupted(&self) {
        let pending = {
            let Ok(db) = lock_db(&self.db) else {
                return;
            };
            store::list_active_with_gopeed(&db).unwrap_or_default()
        };
        for row in pending {
            if let Ok(task) = self.gopeed.get_task(&row.gopeed_id).await {
                let status = task.get("status").and_then(Value::as_str).unwrap_or("");
                if matches!(status, "ready" | "pause" | "wait") {
                    let _ = self.gopeed.resume(&row.gopeed_id).await;
                }
            }
        }
    }

    pub fn has_sync_work(&self) -> bool {
        lock_db(&self.db).is_ok_and(|db| store::has_sync_work(&db))
    }

    pub fn active_task_count(&self) -> ApiResult<i64> {
        let db = lock_db(&self.db)?;
        store::count_active(&db)
    }

    pub fn unfinished_engine_task_count(&self) -> ApiResult<i64> {
        let db = lock_db(&self.db)?;
        store::count_unfinished_engine(&db)
    }

    pub fn migrate_task_paths_in_tx(
        &self,
        tx: &Transaction<'_>,
        old_root: &str,
        to: &Path,
    ) -> ApiResult<()> {
        store::migrate_task_paths_in_tx(tx, old_root, to)
    }

    pub fn list(&self) -> ApiResult<Vec<TaskDto>> {
        let db = lock_db(&self.db)?;
        Ok(store::list_all(&db)?.iter().map(TaskRow::dto).collect())
    }

    pub fn get(&self, id: i64) -> ApiResult<Option<TaskDto>> {
        let db = lock_db(&self.db)?;
        Ok(store::read_row(&db, id)?.map(|r| r.dto()))
    }

    fn get_row(&self, id: i64) -> ApiResult<Option<TaskRow>> {
        let db = lock_db(&self.db)?;
        store::read_row(&db, id)
    }

    pub fn history(&self) -> ApiResult<Vec<TaskDto>> {
        let db = lock_db(&self.db)?;
        Ok(store::list_history(&db)?.iter().map(TaskRow::dto).collect())
    }

    pub fn clear_history(&self) -> ApiResult<i64> {
        let db = lock_db(&self.db)?;
        store::clear_history(&db)
    }

    pub(super) fn validate_destination(&self, destination_id: Option<i64>) -> ApiResult<()> {
        if destination_id.is_some() {
            let storage = self.storage.get();
            let db = lock_db(&self.db)?;
            files::resolve_download_dir(&db, &storage, destination_id)?;
        }
        Ok(())
    }

    /// 创建任务：普通链接、种子和官方网盘直链均由 Gopeed 执行。
    pub async fn create(&self, params: CreateTaskParams) -> ApiResult<TaskDto> {
        let _guard = self.mutation_lock.lock().await;
        self.validate_destination(params.destination_id)?;
        let offline = self.storage.offline_dir();
        std::fs::create_dir_all(&offline).map_err(|e| ApiError::from_io(&e))?;
        let mut url = params.url.clone().unwrap_or_default();
        let mut metadata = json!({});
        let mut temporary_torrent: Option<PathBuf> = None;

        let paths = Paths::new(&self.data_dir);
        if params.source == "uc" {
            metadata = json!({ "uc": params.uc.clone().unwrap_or_else(|| json!({})) });
        } else if matches!(params.source.as_str(), "quark" | "baidu" | "xunlei") {
            metadata = json!({
                "cloud": params.cloud.clone().ok_or_else(|| ApiError::bad_request("缺少网盘任务信息"))?
            });
        } else if params.source == "torrent" {
            if let Some(name) = params.torrent_name.as_deref() {
                let candidate = paths.tmp_torrents_dir.join(basename_of(name));
                if !candidate
                    .to_string_lossy()
                    .to_lowercase()
                    .ends_with(".torrent")
                    || !candidate.exists()
                {
                    return Err(ApiError::internal("无效的 torrent 文件"));
                }
                url = url::Url::from_file_path(&candidate)
                    .map_err(|_| ApiError::bad_request("无效的 torrent 文件路径"))?
                    .to_string();
                temporary_torrent = Some(candidate);
            } else if let Some(id) = params.torrent_id {
                let valid = {
                    let db = lock_db(&self.db)?;
                    files::get_row(&db, id).filter(|r| r.path.to_lowercase().ends_with(".torrent"))
                };
                let Some(row) = valid else {
                    return Err(ApiError::internal("无效的 torrent 文件"));
                };
                url = url::Url::from_file_path(&row.path)
                    .map_err(|_| ApiError::bad_request("无效的 torrent 文件路径"))?
                    .to_string();
            }
        }

        let lower = url.to_lowercase();
        if url.is_empty()
            || !(lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("magnet:")
                || lower.starts_with("file://"))
        {
            if let Some(path) = temporary_torrent {
                let _ = std::fs::remove_file(path);
            }
            return Err(ApiError::internal("链接不合法"));
        }

        if params.source == "torrent" && lower.starts_with("file://") {
            let source = url::Url::parse(&url)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .ok_or_else(|| ApiError::bad_request("无效的 torrent 文件路径"))?;
            if !source
                .to_string_lossy()
                .to_lowercase()
                .ends_with(".torrent")
            {
                return Err(ApiError::bad_request("无效的 torrent 文件"));
            }
            let torrents = &paths.torrents_dir;
            tokio::fs::create_dir_all(torrents)
                .await
                .map_err(|e| ApiError::from_io(&e))?;
            let saved = if source.parent() == Some(torrents.as_path()) {
                source.clone()
            } else {
                let dest = torrents.join(format!("{}-{}.torrent", now_ms(), random_u64()));
                tokio::fs::copy(&source, &dest)
                    .await
                    .map_err(|e| ApiError::from_io(&e))?;
                dest
            };
            url = url::Url::from_file_path(&saved)
                .map_err(|_| ApiError::bad_request("无效的 torrent 文件路径"))?
                .to_string();
            metadata["torrentInfo"] = json!({
                "name": source.file_name().unwrap().to_string_lossy(),
            });
        }

        let generation = self.gopeed.generation();
        metadata["pendingGopeed"] = json!(&generation);
        if let Some(id) = params.destination_id {
            metadata["destinationId"] = json!(id);
        }
        let temp_dir = offline.join(format!("task-{}-{}", now_ms(), random_u64()));
        std::fs::create_dir_all(&temp_dir).map_err(|e| ApiError::from_io(&e))?;
        let (id, final_dir) = {
            let mut db = lock_db(&self.db)?;
            let tx = db.transaction().map_err(ApiError::from_db)?;
            let (id, final_dir) = loop {
                let id = store::insert_queued(
                    &tx,
                    &params.source,
                    &url,
                    &norm_path(&temp_dir),
                    &metadata,
                )?;
                let final_dir = task_staging_dir(&offline, id);
                if final_dir.try_exists().map_err(|e| ApiError::from_io(&e))? {
                    store::delete_by_id(&tx, id)?;
                    continue;
                }
                store::update_target_dir(&tx, id, &norm_path(&final_dir))?;
                std::fs::rename(&temp_dir, &final_dir).map_err(|e| ApiError::from_io(&e))?;
                break (id, final_dir);
            };
            if let Err(error) = tx.commit() {
                let mut error = ApiError::from_db(error);
                if std::fs::rename(&final_dir, &temp_dir).is_err() {
                    error.message.push_str(&format!(
                        "；未能恢复暂存目录，当前位于 {}",
                        final_dir.display()
                    ));
                }
                return Err(error);
            }
            (id, final_dir)
        };

        let result = self
            .create_gopeed_task(&params, &url, &final_dir, &generation)
            .await;
        let result = match result {
            Ok(gid) => {
                let updated =
                    lock_db(&self.db).and_then(|db| store::mark_gopeed_attached(&db, id, &gid));
                if let Err(error) = updated {
                    let db = lock_db(&self.db)?;
                    store::mark_pending(
                        &db,
                        id,
                        &format!("下载任务登记失败，正在重试: {}", error.message),
                    )?;
                }
                self.get(id)?
                    .ok_or_else(|| ApiError::internal("任务登记失败"))
            }
            Err(GopeedRequestError::Rejected(message)) => {
                let db = lock_db(&self.db)?;
                store::mark_error(&db, id, &message)?;
                Err(ApiError::internal(message))
            }
            Err(GopeedRequestError::Uncertain(message)) => {
                {
                    let db = lock_db(&self.db)?;
                    store::mark_pending(
                        &db,
                        id,
                        &format!("正在确认下载任务，若长时间未恢复请重启应用: {message}"),
                    )?;
                }
                self.get(id)?
                    .ok_or_else(|| ApiError::internal("任务登记失败"))
            }
        };
        if let Some(path) = temporary_torrent {
            let _ = std::fs::remove_file(path);
        }
        result
    }

    async fn create_gopeed_task(
        &self,
        params: &CreateTaskParams,
        url: &str,
        final_dir: &Path,
        generation: &str,
    ) -> Result<String, GopeedRequestError> {
        let mut request = json!({ "url": url });
        if let Some(headers) = params
            .headers
            .as_ref()
            .filter(|h| h.as_object().map(|o| !o.is_empty()).unwrap_or(false))
        {
            request["extra"] = json!({ "header": headers });
        }
        let mut opts = json!({ "path": final_dir.to_string_lossy().to_string() });
        if let Some(filename) = params.filename.as_ref().filter(|s| !s.is_empty()) {
            opts["name"] = json!(filename);
        }
        let connections = match params.connections {
            Some(v) => v,
            None if params.source == "uc" => {
                self.get_config()
                    .map_err(|error| GopeedRequestError::Rejected(error.message))?
                    .uc_connections
            }
            None if params.source == "baidu" => 64,
            None if matches!(params.source.as_str(), "url" | "quark" | "xunlei") => {
                self.get_config()
                    .map_err(|error| GopeedRequestError::Rejected(error.message))?
                    .http_connections
            }
            None => 0,
        };
        if connections > 0
            && matches!(
                params.source.as_str(),
                "uc" | "url" | "quark" | "baidu" | "xunlei"
            )
        {
            opts["extra"] = json!({ "connections": connections });
        }
        self.gopeed.create_task(request, opts, generation).await
    }

    pub async fn pause(&self, id: i64) -> ApiResult<TaskDto> {
        let _guard = self.mutation_lock.lock().await;
        let row = self
            .get_row(id)?
            .ok_or_else(|| ApiError::internal("任务不存在"))?;
        if row.gopeed_id.is_empty() {
            if row.status == "queued" {
                return Err(ApiError::bad_request("下载任务正在确认，请稍后重试"));
            }
            return Err(ApiError::internal("任务不存在"));
        }
        self.gopeed
            .pause(&row.gopeed_id)
            .await
            .map_err(ApiError::internal)?;
        {
            let db = lock_db(&self.db)?;
            store::mark_status(&db, id, "paused")?;
        }
        self.get(id)?
            .ok_or_else(|| ApiError::internal("任务不存在"))
    }

    pub async fn resume(&self, id: i64) -> ApiResult<TaskDto> {
        let _guard = self.mutation_lock.lock().await;
        let row = self
            .get_row(id)?
            .ok_or_else(|| ApiError::internal("任务不存在"))?;
        if row.gopeed_id.is_empty() {
            return Err(ApiError::internal("任务不存在"));
        }
        self.gopeed
            .resume(&row.gopeed_id)
            .await
            .map_err(ApiError::internal)?;
        {
            let db = lock_db(&self.db)?;
            store::mark_status(&db, id, "running")?;
        }
        self.get(id)?
            .ok_or_else(|| ApiError::internal("任务不存在"))
    }

    pub async fn remove(&self, id: i64, force: bool) -> ApiResult<()> {
        let _guard = self.mutation_lock.lock().await;
        let row = self
            .get_row(id)?
            .ok_or_else(|| ApiError::internal("任务不存在"))?;
        if row.gopeed_id.is_empty()
            && matches!(row.status.as_str(), "queued" | "running")
            && row
                .meta()
                .get("pendingGopeed")
                .and_then(Value::as_str)
                .is_some()
        {
            return Err(ApiError::bad_request(
                "下载任务正在确认，请稍后重试；若长时间未恢复请重启应用",
            ));
        }
        let storage_root = self.storage.get();
        let offline_dir = storage_root.join(OFFLINE_DIR_NAME);
        let staging = task_staging_dir(&offline_dir, id);
        // 强制删除只清理该任务的暂存目录，已登记文件由文件管理器删除。
        // 旧版本完成任务的 target_dir 可能是存储根，绝不能交给引擎或递归删除。
        if force
            && !norm_path(&staging).eq_ignore_ascii_case(&row.target_dir)
            && row.status != "done"
        {
            return Err(ApiError::bad_request("任务暂存路径不匹配，拒绝删除文件"));
        }
        if !row.gopeed_id.is_empty() {
            let result = self.gopeed.remove(&row.gopeed_id, false).await;
            if matches!(row.status.as_str(), "queued" | "running" | "paused") {
                result.map_err(ApiError::internal)?;
            }
        }
        if force && staging.exists() {
            let offline = std::fs::canonicalize(offline_dir).map_err(|e| ApiError::from_io(&e))?;
            let storage = std::fs::canonicalize(storage_root).map_err(|e| ApiError::from_io(&e))?;
            let target = std::fs::canonicalize(&staging).map_err(|e| ApiError::from_io(&e))?;
            if offline.parent() != Some(storage.as_path())
                || offline.file_name() != Some(std::ffi::OsStr::new(OFFLINE_DIR_NAME))
                || target.parent() != Some(offline.as_path())
                || target.file_name() != staging.file_name()
            {
                return Err(ApiError::bad_request("非法任务暂存路径"));
            }
            std::fs::remove_dir_all(&target).map_err(|e| ApiError::from_io(&e))?;
        }
        let db = lock_db(&self.db)?;
        store::delete_by_id(&db, id)
    }

    /// 同步一轮 gopeed 任务结果。
    pub async fn sync_from_gopeed(&self) -> ApiResult<()> {
        sync::sync_from_gopeed(self).await
    }
}
