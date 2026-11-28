//! Gopeed 任务状态轮询同步、字节增量测速与 UC 直链过期刷新。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::backend::cloud::uc;
use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::files;
use crate::backend::gopeed::GopeedManager;
use crate::backend::settings;
use crate::backend::util::{json_i64, json_u64, json_value_string, now_iso, now_ms};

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
    pub fn calculate(&self, id: i64, running: bool, total: u64, downloaded: u64) -> i64 {
        if !running || total == 0 {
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
    let gopeed_tasks = service
        .gopeed
        .list_tasks()
        .await
        .map_err(ApiError::internal)?;
    let by_id: HashMap<String, Value> = gopeed_tasks
        .into_iter()
        .filter_map(|task| json_value_string(task.get("id")).map(|id| (id, task)))
        .collect();
    let local_rows = {
        let db = lock_db(&service.db)?;
        store::list_unfinished_with_gopeed(&db)?
    };
    for row in local_rows {
        let Some(g) = by_id.get(&row.gopeed_id) else {
            continue;
        };
        let meta = row.meta();
        let status =
            GopeedManager::map_status(g.get("status").and_then(Value::as_str).unwrap_or(""));
        if status == "error" && row.status != "cookie_expired" {
            match classify_uc_error(service, &row, g, &meta).await {
                Some("cookie_expired") => {
                    let db = lock_db(&service.db)?;
                    store::mark_cookie_expired(&db, row.id, "UC Cookie 已失效，请在设置中更新");
                    continue;
                }
                Some("retry") if refresh_uc_url(service, &row, meta.clone()).await => {
                    continue;
                }
                _ => {}
            }
        }
        if status == "done" && row.status != "done" {
            let name = g.get("name").and_then(Value::as_str).unwrap_or("离线任务");
            let register_result = {
                let storage = service.storage.get();
                let db = lock_db(&service.db)?;
                files::register_completed_download(&db, &storage, row.id, &row.target_dir, name)
            };
            if let Err(err) = register_result {
                let db = lock_db(&service.db)?;
                store::mark_error(&db, row.id, &format!("文件登记失败: {}", err.message));
                continue;
            }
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
            store::update_metadata(&db, row.id, &meta);
        }
        let downloaded = json_u64(g.get("progress").and_then(|p| p.get("downloaded")))
            .unwrap_or(0)
            .min(total);
        let progress = if status == "done" {
            100.0
        } else if total > 0 {
            ((downloaded as f64 / total as f64 * 1000.0).round() / 10.0).min(100.0)
        } else {
            0.0
        };
        let speed = service
            .speed_tracker
            .calculate(row.id, status == "running", total, downloaded);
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
        );
    }
    Ok(())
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
        settings::get_uc_cookie(&db, &service.data_dir)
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

/// UC 直链刷新：换新会话和 URL，删除旧 gopeed 任务后重建（保留已下载文件）。
async fn refresh_uc_url(service: &TaskService, row: &TaskRow, mut meta: Value) -> bool {
    let Some(uc_meta) = meta.get("uc").cloned() else {
        return false;
    };
    let Some(uc_obj) = uc_meta.as_object() else {
        return false;
    };
    let share_id = uc_obj.get("shareId").and_then(Value::as_str).unwrap_or("");
    let fid = uc_obj.get("fid").and_then(Value::as_str).unwrap_or("");
    if share_id.is_empty() || fid.is_empty() {
        return false;
    }
    let retry_count = json_i64(uc_obj.get("retryCount")).unwrap_or(0);
    if retry_count >= 5 {
        return false;
    }
    let last_refresh = json_i64(uc_obj.get("lastRefreshAt")).unwrap_or(0);
    if now_ms() - last_refresh < 30_000 {
        return false;
    }
    let cookie = {
        let Ok(db) = lock_db(&service.db) else {
            return false;
        };
        settings::get_uc_cookie(&db, &service.data_dir)
    };
    if cookie.is_empty() {
        if let Ok(db) = lock_db(&service.db) {
            store::mark_cookie_expired(&db, row.id, "需要 UC Cookie 才能刷新下载链接");
        }
        return true;
    }
    let share_link = uc_obj
        .get("shareLink")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://drive.uc.cn/s/{share_id}"));
    let session = match uc::get_ctoken(&share_link, &cookie).await {
        Ok(session) => session,
        Err(err) => return record_refresh_error(service, row, meta, retry_count, err),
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
                    Err(err) => return record_refresh_error(service, row, meta, retry_count, err),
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
                Err(err) => return record_refresh_error(service, row, meta, retry_count, err),
            };
            let Some(file) = files.iter().find(|f| f.fid == fid) else {
                return record_refresh_error(
                    service,
                    row,
                    meta,
                    retry_count,
                    "分享文件已失效".to_string(),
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
                Err(err) => return record_refresh_error(service, row, meta, retry_count, err),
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
        if let Ok(db) = lock_db(&service.db) {
            store::mark_cookie_expired(&db, row.id, "UC Cookie 已失效，请在设置中更新");
        }
        return true;
    }
    if probe.kind == "url_invalid" {
        if let Ok(db) = lock_db(&service.db) {
            store::update_refresh_error(&db, row.id, "刷新链接后签名仍无效，请稍后重试", &meta);
        }
        return false;
    }

    let _ = service.gopeed.remove(&row.gopeed_id, false).await;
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
    let gid = match service.gopeed.create_task(request, opts).await {
        Ok(v) => v,
        Err(err) => return record_refresh_error(service, row, meta, retry_count, err),
    };
    if let Some(obj) = meta.as_object_mut() {
        let mut next_uc = uc_obj.clone();
        next_uc.insert("stoken".to_string(), json!(stoken));
        next_uc.insert("shareFidToken".to_string(), json!(share_fid_token));
        next_uc.insert("retryCount".to_string(), json!(retry_count + 1));
        next_uc.insert("lastRefreshAt".to_string(), json!(now_ms()));
        obj.insert("uc".to_string(), Value::Object(next_uc));
    }
    if let Ok(db) = lock_db(&service.db) {
        store::update_refreshed_uc(&db, row.id, &gid, &url, &meta);
    }
    true
}

fn record_refresh_error(
    service: &TaskService,
    row: &TaskRow,
    mut meta: Value,
    retry_count: i64,
    error: String,
) -> bool {
    if let Some(obj) = meta.as_object_mut() {
        if let Some(uc) = obj.get_mut("uc").and_then(Value::as_object_mut) {
            uc.insert("retryCount".to_string(), json!(retry_count + 1));
            uc.insert("lastRefreshAt".to_string(), json!(now_ms()));
        }
    }
    if let Ok(db) = lock_db(&service.db) {
        store::update_refresh_error(&db, row.id, &format!("刷新链接失败: {error}"), &meta);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::SpeedTracker;

    #[test]
    fn speed_tracker_clears_when_stopped_or_zero_total() {
        let tracker = SpeedTracker::default();
        assert_eq!(tracker.calculate(1, true, 1000, 100), 0);
        assert_eq!(tracker.calculate(1, false, 1000, 100), 0);
        assert_eq!(tracker.calculate(1, true, 0, 100), 0);
    }
}
