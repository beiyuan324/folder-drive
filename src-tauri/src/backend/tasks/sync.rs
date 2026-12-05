//! Gopeed 任务状态轮询同步、字节增量测速与 UC 直链过期刷新。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::backend::cloud::uc;
use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::files;
use crate::backend::gopeed::{GopeedManager, GopeedRequestError};
use crate::backend::settings;
use crate::backend::util::{
    canonical_path, json_i64, json_u64, json_value_string, norm_path, now_iso, now_ms,
};

use super::store::{self, TaskRow};
use super::TaskService;

#[derive(Debug, Clone, Copy)]
struct SpeedPoint {
    bytes: u64,
    at: Instant,
}

#[derive(Default)]
pub(super) struct SpeedTracker {
    cache: Mutex<HashMap<i64, SpeedPoint>>,
}

impl SpeedTracker {
    pub fn calculate(&self, id: i64, running: bool, downloaded: u64) -> i64 {
        if !running {
            self.cache.lock().unwrap().remove(&id);
            return 0;
        }
        let now = Instant::now();
        let mut cache = self.cache.lock().unwrap();
        let speed = cache
            .get(&id)
            .and_then(|prev| {
                let elapsed = now.duration_since(prev.at);
                if elapsed >= Duration::from_millis(500) && downloaded >= prev.bytes {
                    Some(((downloaded - prev.bytes) as f64 / elapsed.as_secs_f64()).round() as i64)
                } else {
                    None
                }
            })
            .unwrap_or(0);
        cache.insert(
            id,
            SpeedPoint {
                bytes: downloaded,
                at: now,
            },
        );
        speed
    }
}

pub(super) async fn sync_from_gopeed(service: &TaskService) -> ApiResult<()> {
    let _guard = service.mutation_lock.lock().await;
    let generation = service.gopeed.generation();
    let gopeed_tasks = service
        .gopeed
        .list_tasks()
        .await
        .map_err(ApiError::internal)?;
    if service.gopeed.generation() != generation {
        return Err(ApiError::internal("下载引擎在同步时重新启动"));
    }
    let mut by_id = HashMap::new();
    let mut complete_ids = true;
    for task in gopeed_tasks {
        match json_value_string(task.get("id")).filter(|id| !id.is_empty()) {
            Some(id) => {
                if by_id.insert(id, task).is_some() {
                    complete_ids = false;
                }
            }
            None => complete_ids = false,
        }
    }
    let local_rows = {
        let db = lock_db(&service.db)?;
        store::list_unfinished_for_sync(&db)?
    };
    let mut first_error = None;
    for mut row in local_rows {
        if row.gopeed_id.is_empty() {
            let metadata = row.meta();
            let Some(pending_generation) = metadata.get("pendingGopeed").and_then(Value::as_str)
            else {
                continue;
            };
            let target_dir = row.target_dir.clone();
            let canonical_target = canonical_path(Path::new(&target_dir)).ok();
            let mut matching = by_id.iter().filter(|(_, task)| {
                let Some(path) = task
                    .get("meta")
                    .and_then(|meta| meta.get("opts"))
                    .and_then(|opts| opts.get("path"))
                    .and_then(Value::as_str)
                else {
                    return false;
                };
                let path = Path::new(path);
                norm_path(path).eq_ignore_ascii_case(&target_dir)
                    || canonical_target.as_ref().is_some_and(|target| {
                        canonical_path(path).is_ok_and(|path| {
                            norm_path(&path).eq_ignore_ascii_case(&norm_path(target))
                        })
                    })
            });
            match (complete_ids, matching.next(), matching.next()) {
                (false, _, _) => {
                    let message = "下载引擎任务列表不完整，无法确认下载任务";
                    if row.error != message {
                        let db = lock_db(&service.db)?;
                        store::mark_pending(&db, row.id, message)?;
                    }
                    continue;
                }
                (true, Some((id, task)), None) => {
                    let resume = pending_generation != generation.as_str()
                        && task.get("status").and_then(Value::as_str) == Some("pause");
                    if resume {
                        if let Err(error) = service.gopeed.resume(id).await {
                            first_error.get_or_insert(ApiError::internal(error));
                            continue;
                        }
                    }
                    {
                        let db = lock_db(&service.db)?;
                        if let Err(error) = store::mark_gopeed_attached(&db, row.id, id) {
                            first_error.get_or_insert(error);
                            continue;
                        }
                        row = store::read_row(&db, row.id)?
                            .ok_or_else(|| ApiError::internal("任务登记失败"))?;
                    }
                    if resume {
                        continue;
                    }
                }
                (true, Some(_), Some(_)) => {
                    let message = "多个下载引擎任务对应同一暂存目录，请检查后重试";
                    if row.error != message {
                        let db = lock_db(&service.db)?;
                        store::mark_pending(&db, row.id, message)?;
                    }
                    continue;
                }
                (true, None, _) => {
                    let paths_complete = by_id.values().all(|task| {
                        task.get("meta")
                            .and_then(|meta| meta.get("opts"))
                            .and_then(|opts| opts.get("path"))
                            .and_then(Value::as_str)
                            .is_some_and(|path| !path.is_empty())
                    });
                    // 只有原引擎退出后，缺少匹配任务才能说明在途创建已结束。
                    if paths_complete && pending_generation != generation.as_str() {
                        let db = lock_db(&service.db)?;
                        store::mark_error(&db, row.id, "下载任务创建中断，请在历史记录中重新下载")?;
                    } else if !paths_complete {
                        let message = "下载引擎返回的任务路径不完整，无法确认下载任务";
                        if row.error != message {
                            let db = lock_db(&service.db)?;
                            store::mark_pending(&db, row.id, message)?;
                        }
                    } else {
                        let message = "正在确认下载任务，若长时间未恢复请重启应用";
                        if row.error != message {
                            let db = lock_db(&service.db)?;
                            store::mark_pending(&db, row.id, message)?;
                        }
                    }
                    continue;
                }
            }
        }
        let Some(g) = by_id.get(&row.gopeed_id) else {
            continue;
        };
        let meta = row.meta();
        let status =
            GopeedManager::map_status(g.get("status").and_then(Value::as_str).unwrap_or(""));
        if status == "error" {
            if matches!(row.status.as_str(), "error" | "cookie_expired") {
                continue;
            }
            match classify_uc_error(service, &row, g, &meta).await {
                Some("cookie_expired") => {
                    let db = lock_db(&service.db)?;
                    store::mark_cookie_expired(&db, row.id, "UC Cookie 已失效，请在设置中更新")?;
                    continue;
                }
                Some("retry") if refresh_uc_url(service, &row, meta.clone()).await? => {
                    continue;
                }
                _ => {}
            }
        }
        if status == "done" && row.status != "done" {
            let name = g.get("name").and_then(Value::as_str).unwrap_or("离线任务");
            let register_result = {
                let _guard = service.storage.registration_lock.lock().await;
                let storage = service.storage.get();
                let mut db = lock_db(&service.db)?;
                files::register_completed_download(
                    &mut db,
                    &storage,
                    row.id,
                    &row.target_dir,
                    name,
                    meta["destinationId"].as_i64(),
                    |tx, destination_missing| {
                        if destination_missing {
                            let mut meta = meta;
                            meta.as_object_mut().unwrap().remove("destinationId");
                            meta["destinationMissing"] = json!(true);
                            store::update_metadata(tx, row.id, &meta)?;
                        }
                        store::update_sync_state(tx, row.id, "done", 100.0, 0, Some(&now_iso()), "")
                    },
                )
            };
            if let Err(err) = register_result {
                let db = lock_db(&service.db)?;
                store::mark_error(&db, row.id, &format!("文件登记失败: {}", err.message))?;
                first_error.get_or_insert(err);
                continue;
            }
            continue;
        }
        let total = json_u64(g.get("size"))
            .or_else(|| {
                g.get("meta")
                    .and_then(|m| m.get("res"))
                    .and_then(|r| json_u64(r.get("size")))
            })
            .unwrap_or(0);
        let mut meta = meta;
        if total > 0 && meta.get("total").is_none() {
            if let Some(obj) = meta.as_object_mut() {
                obj.insert("total".to_string(), json!(total));
            }
            let db = lock_db(&service.db)?;
            store::update_metadata(&db, row.id, &meta)?;
        }
        let downloaded = json_u64(g.get("progress").and_then(|p| p.get("downloaded"))).unwrap_or(0);
        let downloaded = if total > 0 {
            downloaded.min(total)
        } else {
            downloaded
        };
        let progress = if status == "done" {
            100.0
        } else if total > 0 {
            ((downloaded as f64 / total as f64 * 1000.0).round() / 10.0).min(100.0)
        } else {
            0.0
        };
        let speed = service
            .speed_tracker
            .calculate(row.id, status == "running", downloaded);
        let finished_at = (status == "done").then(now_iso);
        let error = if status == "done" {
            String::new()
        } else if status == "error" {
            "下载失败".to_string()
        } else {
            row.error.clone()
        };
        let db = lock_db(&service.db)?;
        store::update_sync_state(
            &db,
            row.id,
            status,
            progress,
            speed,
            finished_at.as_deref(),
            &error,
        )?;
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

async fn classify_uc_error(
    service: &TaskService,
    row: &TaskRow,
    g: &Value,
    meta: &Value,
) -> Option<&'static str> {
    let uc_meta = meta.get("uc")?;
    if !uc_meta.is_object() {
        return None;
    }
    let message = g
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if message.contains("cookie")
        || message.contains("require login")
        || message.contains("authentication failed")
        || message.contains("login required")
    {
        return Some("cookie_expired");
    }
    if ["401", "403", "404", "expired", "signature", "error code 22"]
        .iter()
        .any(|needle| message.contains(needle))
    {
        return Some("retry");
    }
    let cookie = {
        let db = lock_db(&service.db).ok()?;
        settings::get_uc_cookie(&db, &service.data_dir).ok()?
    };
    let probe = uc::probe_download_url(
        &service.client,
        &row.source_url,
        &cookie,
        Duration::from_secs(8),
    )
    .await;
    match probe.kind {
        "cookie_expired" => Some("cookie_expired"),
        "url_invalid" => Some("retry"),
        _ => None,
    }
}

/// UC 直链刷新：换新会话和 URL 后重建 gopeed 任务。
async fn refresh_uc_url(service: &TaskService, row: &TaskRow, meta: Value) -> ApiResult<bool> {
    let Some(uc_meta) = meta.get("uc").cloned() else {
        return Ok(false);
    };
    let Some(uc_obj) = uc_meta.as_object() else {
        return Ok(false);
    };
    let share_id = uc_obj.get("shareId").and_then(Value::as_str).unwrap_or("");
    let fid = uc_obj.get("fid").and_then(Value::as_str).unwrap_or("");
    if share_id.is_empty() || fid.is_empty() {
        return Ok(false);
    }
    let retry_count = json_i64(uc_obj.get("retryCount")).unwrap_or(0);
    if retry_count >= 5 {
        let db = lock_db(&service.db)?;
        store::mark_error(&db, row.id, "UC 下载链接刷新次数已用尽，请重新下载")?;
        return Ok(true);
    }
    let last_refresh = json_i64(uc_obj.get("lastRefreshAt")).unwrap_or(0);
    if now_ms() - last_refresh < 30_000 {
        return Ok(true);
    }
    let cookie = {
        let db = lock_db(&service.db)?;
        match settings::get_uc_cookie(&db, &service.data_dir) {
            Ok(cookie) => cookie,
            Err(err) => {
                store::mark_error(&db, row.id, &err.message)?;
                return Ok(true);
            }
        }
    };
    if cookie.is_empty() {
        let db = lock_db(&service.db)?;
        store::mark_cookie_expired(&db, row.id, "需要 UC Cookie 才能刷新下载链接")?;
        return Ok(true);
    }
    let share_link = uc_obj
        .get("shareLink")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://drive.uc.cn/s/{share_id}"));
    let session = match uc::get_ctoken(&share_link, &cookie).await {
        Ok(session) => session,
        Err(err) => return record_refresh_error(service, row, meta, retry_count, err, true),
    };
    let old_stoken = uc_obj.get("stoken").and_then(Value::as_str).unwrap_or("");
    let old_token = uc_obj
        .get("shareFidToken")
        .and_then(Value::as_str)
        .unwrap_or("");
    let (stoken, share_fid_token, url) = match uc::get_download_url(
        &service.client,
        share_id,
        old_stoken,
        fid,
        old_token,
        &session.ctoken,
        &session.cookies,
    )
    .await
    {
        Ok(url) => (old_stoken.to_string(), old_token.to_string(), url),
        Err(_) => {
            let stoken =
                match uc::get_stoken(&service.client, share_id, &session.ctoken, &session.cookies)
                    .await
                {
                    Ok(v) => v,
                    Err(err) => {
                        return record_refresh_error(service, row, meta, retry_count, err, true)
                    }
                };
            let files = match uc::find_files(
                &service.client,
                share_id,
                &stoken,
                &session.ctoken,
                &session.cookies,
                None,
            )
            .await
            {
                Ok(v) => v,
                Err(err) => {
                    return record_refresh_error(service, row, meta, retry_count, err, true)
                }
            };
            let Some(file) = files.iter().find(|f| f.fid == fid) else {
                return record_refresh_error(
                    service,
                    row,
                    meta,
                    retry_count,
                    "分享文件已失效".to_string(),
                    true,
                );
            };
            let token = file.share_fid_token.clone();
            let url = match uc::get_download_url(
                &service.client,
                share_id,
                &stoken,
                fid,
                &token,
                &session.ctoken,
                &session.cookies,
            )
            .await
            {
                Ok(v) => v,
                Err(err) => {
                    return record_refresh_error(service, row, meta, retry_count, err, true)
                }
            };
            (stoken, token, url)
        }
    };
    let probe = uc::probe_download_url(
        &service.client,
        &url,
        &session.cookies,
        Duration::from_secs(8),
    )
    .await;
    if probe.kind == "cookie_expired" {
        let db = lock_db(&service.db)?;
        store::mark_cookie_expired(&db, row.id, "UC Cookie 已失效，请在设置中更新")?;
        return Ok(true);
    }
    if probe.kind == "url_invalid" {
        return record_refresh_error(
            service,
            row,
            meta,
            retry_count,
            "刷新链接后签名仍无效".to_string(),
            true,
        );
    }

    attach_refreshed_uc(service, row, meta, stoken, share_fid_token, url, session).await
}

async fn attach_refreshed_uc(
    service: &TaskService,
    row: &TaskRow,
    mut meta: Value,
    stoken: String,
    share_fid_token: String,
    url: String,
    session: uc::UcSession,
) -> ApiResult<bool> {
    let uc_obj = meta["uc"].as_object().expect("已验证 UC 元数据").clone();
    let retry_count = json_i64(uc_obj.get("retryCount")).unwrap_or(0);
    if let Err(err) = service.gopeed.remove(&row.gopeed_id, false).await {
        return record_refresh_error(
            service,
            row,
            meta,
            retry_count,
            format!("移除旧下载任务失败: {err}"),
            false,
        );
    }
    let headers = uc::download_headers(&session.cookies, &session.ctoken);
    let request = json!({ "url": url, "extra": { "header": headers } });
    let mut opts = json!({ "path": row.target_dir });
    if let Some(filename) = uc_obj
        .get("filename")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        opts["name"] = json!(filename);
    }
    let generation = service.gopeed.generation();
    let obj = meta.as_object_mut().expect("已验证 UC 元数据");
    let mut next_uc = uc_obj.clone();
    next_uc.insert("stoken".to_string(), json!(stoken));
    next_uc.insert("shareFidToken".to_string(), json!(share_fid_token));
    next_uc.insert("retryCount".to_string(), json!(retry_count + 1));
    next_uc.insert("lastRefreshAt".to_string(), json!(now_ms()));
    obj.insert("uc".to_string(), Value::Object(next_uc));
    obj.insert("pendingGopeed".to_string(), json!(&generation));
    {
        let db = lock_db(&service.db)?;
        if let Err(error) = store::update_refreshed_uc(&db, row.id, "", &url, &meta) {
            store::mark_error(&db, row.id, &format!("刷新链接登记失败: {}", error.message))?;
            return Err(error);
        }
    }
    let gid = match service.gopeed.create_task(request, opts, &generation).await {
        Ok(v) => v,
        Err(GopeedRequestError::Rejected(err)) => {
            return record_refresh_error(
                service,
                row,
                meta,
                retry_count,
                format!("重建下载任务失败，请在历史记录中重新下载: {err}"),
                false,
            )
        }
        Err(GopeedRequestError::Uncertain(err)) => {
            let db = lock_db(&service.db)?;
            store::mark_pending(
                &db,
                row.id,
                &format!("正在确认下载任务，若长时间未恢复请重启应用: {err}"),
            )?;
            return Ok(true);
        }
    };
    let updated =
        lock_db(&service.db).and_then(|db| store::mark_gopeed_attached(&db, row.id, &gid));
    if let Err(mut err) = updated {
        let removed = match service.gopeed.remove(&gid, false).await {
            Ok(_) => true,
            Err(cleanup_error) => {
                err.message
                    .push_str(&format!("；移除新下载任务失败: {cleanup_error}"));
                false
            }
        };
        if let Err(record_error) = lock_db(&service.db).and_then(|db| {
            let message = format!("刷新链接登记失败: {}", err.message);
            if removed {
                store::mark_error(&db, row.id, &message)
            } else {
                store::mark_pending(&db, row.id, &message)
            }
        }) {
            err.message
                .push_str(&format!("；记录任务错误失败: {record_error}"));
        }
        return Err(err);
    }
    Ok(true)
}

fn record_refresh_error(
    service: &TaskService,
    row: &TaskRow,
    mut meta: Value,
    retry_count: i64,
    error: String,
    retryable: bool,
) -> ApiResult<bool> {
    if let Some(obj) = meta.as_object_mut() {
        if let Some(uc) = obj.get_mut("uc").and_then(Value::as_object_mut) {
            uc.insert("retryCount".to_string(), json!(retry_count + 1));
            uc.insert("lastRefreshAt".to_string(), json!(now_ms()));
        }
    }
    let status = if retryable && retry_count + 1 < 5 {
        "queued"
    } else {
        "error"
    };
    let db = lock_db(&service.db)?;
    store::update_refresh_error(
        &db,
        row.id,
        status,
        &format!("刷新链接失败: {error}"),
        &meta,
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{
        attach_refreshed_uc, record_refresh_error, store, sync_from_gopeed, SpeedPoint,
        SpeedTracker, TaskService,
    };
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use axum::{
        extract::Path,
        routing::{delete, get},
        Json, Router,
    };
    use serde_json::json;

    use crate::backend::{
        cloud::uc::UcSession, config::Storage, db, gopeed::GopeedManager,
        http_client::direct_client, update_gate::UpdateGate,
    };

    async fn refresh_fixture(
        scenario: &'static str,
    ) -> (
        Arc<TaskService>,
        i64,
        Arc<Mutex<Vec<String>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let actions = Arc::new(Mutex::new(Vec::new()));
        let deletions = actions.clone();
        let creations = actions.clone();
        let router = Router::new()
            .route(
                "/api/v1/tasks",
                get(|| async {
                    Json(json!({"code":0,"data":[{"id":"old-id","status":"error","error":"403"}]}))
                })
                .post(move || {
                    let actions = creations.clone();
                    async move {
                        actions.lock().unwrap().push("create".to_string());
                        if scenario == "create_error" {
                            Json(json!({"code":1,"msg":"创建失败"}))
                        } else {
                            Json(json!({"code":0,"data":"new-id"}))
                        }
                    }
                }),
            )
            .route(
                "/api/v1/tasks/{id}",
                delete(move |Path(id): Path<String>| {
                    let actions = deletions.clone();
                    async move {
                        actions.lock().unwrap().push(format!("delete:{id}"));
                        if scenario == "remove_error" && id == "old-id" {
                            Json(json!({"code":1,"msg":"移除失败"}))
                        } else {
                            Json(json!({"code":0,"data":null}))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let manager = GopeedManager::new("unused.exe".into(), std::env::temp_dir(), None);
        manager.set_test_base(format!("http://{address}"));
        let db = db::open_db(std::path::Path::new(":memory:")).unwrap();
        let meta = json!({"uc":{"shareId":"share","fid":"file","filename":"file.bin"}});
        let id = store::insert_queued(&db, "uc", "http://old", "C:/test/task-1", &meta).unwrap();
        store::mark_gopeed_attached(&db, id, "old-id").unwrap();
        if scenario == "db_error" {
            db.execute_batch("CREATE TRIGGER reject_refreshed_id BEFORE UPDATE OF gopeed_id ON tasks WHEN NEW.gopeed_id = 'new-id' BEGIN SELECT RAISE(ABORT, '数据库写入失败'); END;").unwrap();
        }
        let service = TaskService::new(
            Arc::new(Mutex::new(db)),
            Storage::new("C:/test".into()),
            std::env::temp_dir(),
            manager,
            direct_client(),
            Duration::from_secs(2),
            UpdateGate::default(),
        );
        (service, id, actions, server)
    }

    #[tokio::test]
    async fn uc_refresh_reconciles_engine_and_database_failures() {
        for scenario in ["remove_error", "create_error", "db_error", "success"] {
            let (service, id, actions, server) = refresh_fixture(scenario).await;
            let row = service.get_row(id).unwrap().unwrap();
            let result = attach_refreshed_uc(
                &service,
                &row,
                row.meta(),
                "new-stoken".into(),
                "new-token".into(),
                "http://new".into(),
                UcSession {
                    stoken: "".into(),
                    ctoken: "test".into(),
                    cookies: "test=1".into(),
                },
            )
            .await;
            let current = service.get_row(id).unwrap().unwrap();
            let calls = actions.lock().unwrap().clone();
            match scenario {
                "remove_error" => {
                    assert!(result.is_ok());
                    assert_eq!(calls, ["delete:old-id"]);
                    assert_eq!(current.status, "error");
                    assert!(current.error.contains("移除旧下载任务失败"));
                }
                "create_error" => {
                    assert!(result.is_ok());
                    assert_eq!(calls, ["delete:old-id", "create"]);
                    assert_eq!(current.status, "error");
                    assert!(current.error.contains("重建下载任务失败"));
                    sync_from_gopeed(&service).await.unwrap();
                    assert_eq!(service.get_row(id).unwrap().unwrap().error, current.error);
                }
                "db_error" => {
                    assert!(result.is_err());
                    assert_eq!(calls, ["delete:old-id", "create", "delete:new-id"]);
                    assert_eq!(current.status, "error");
                    assert!(current.error.contains("刷新链接登记失败"));
                }
                _ => {
                    assert!(result.is_ok());
                    assert_eq!(calls, ["delete:old-id", "create"]);
                    assert_eq!(current.gopeed_id, "new-id");
                    assert_eq!(current.status, "queued");
                    assert_eq!(current.meta()["uc"]["retryCount"], 1);
                }
            }
            server.abort();
        }
    }

    #[tokio::test]
    async fn uc_refresh_waits_between_attempts_and_stops_after_five_failures() {
        let (service, id, _, server) = refresh_fixture("success").await;
        for attempt in 0..5 {
            let row = service.get_row(id).unwrap().unwrap();
            record_refresh_error(
                &service,
                &row,
                row.meta(),
                attempt,
                "本地夹具失败".into(),
                true,
            )
            .unwrap();
            let current = service.get_row(id).unwrap().unwrap();
            assert_eq!(current.meta()["uc"]["retryCount"], attempt + 1);
            assert_eq!(current.status, if attempt < 4 { "queued" } else { "error" });
            assert!(current.error.contains("本地夹具失败"));
            if attempt == 0 {
                assert!(service.has_sync_work());
                sync_from_gopeed(&service).await.unwrap();
                let waiting = service.get_row(id).unwrap().unwrap();
                assert_eq!(waiting.status, "queued");
                assert_eq!(waiting.error, current.error);
                assert_eq!(waiting.meta()["uc"]["retryCount"], 1);
            }
        }
        assert!(!service.has_sync_work());
        server.abort();
    }

    #[test]
    fn speed_tracker_clears_when_stopped() {
        let tracker = SpeedTracker::default();
        assert_eq!(tracker.calculate(1, true, 100), 0);
        assert_eq!(tracker.calculate(1, false, 100), 0);
    }

    #[test]
    fn speed_uses_downloaded_bytes_when_total_size_is_unknown() {
        let tracker = SpeedTracker::default();
        tracker.cache.lock().unwrap().insert(
            1,
            SpeedPoint {
                bytes: 100,
                at: Instant::now() - Duration::from_secs(1),
            },
        );
        assert!(tracker.calculate(1, true, 1100) > 0);
    }
}
