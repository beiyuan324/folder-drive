//! SQLite `tasks` 表的唯一权威持久化模块。

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::models::TaskDto;
use crate::backend::util::{norm_path, now_iso, relative_suffix};

const HISTORY_STATUS_FILTER: &str = "status IN ('done','error','cookie_expired','replaced')";
const TASK_COLUMNS: &str = "id, gopeed_id, source, source_url, status, progress, speed, error, target_dir, metadata, created_at, updated_at, finished_at";

#[derive(Debug, Clone)]
pub(super) struct TaskRow {
    pub id: i64,
    pub gopeed_id: String,
    pub source: String,
    pub source_url: String,
    pub status: String,
    pub progress: f64,
    pub speed: i64,
    pub error: String,
    pub target_dir: String,
    pub metadata: String,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

impl TaskRow {
    pub fn dto(&self) -> TaskDto {
        TaskDto {
            id: self.id,
            gopeed_id: self.gopeed_id.clone(),
            source: self.source.clone(),
            source_url: self.source_url.clone(),
            status: self.status.clone(),
            progress: self.progress,
            speed: self.speed,
            error: self.error.clone(),
            target_dir: self.target_dir.clone(),
            metadata: self.meta(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            finished_at: self.finished_at.clone(),
        }
    }

    pub fn meta(&self) -> Value {
        serde_json::from_str(&self.metadata).unwrap_or_else(|_| json!({}))
    }
}

fn task_from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        id: row.get(0)?,
        gopeed_id: row.get(1)?,
        source: row.get(2)?,
        source_url: row.get(3)?,
        status: row.get(4)?,
        progress: row.get(5)?,
        speed: row.get(6)?,
        error: row.get(7)?,
        target_dir: row.get(8)?,
        metadata: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        finished_at: row.get(12)?,
    })
}

fn query_rows(db: &Connection, clause: &str) -> ApiResult<Vec<TaskRow>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks {clause}");
    let mut stmt = db.prepare(&sql).map_err(ApiError::from_db)?;
    let mapped = stmt
        .query_map([], task_from_sql)
        .map_err(ApiError::from_db)?;
    mapped.map(|r| r.map_err(ApiError::from_db)).collect()
}

pub(super) fn read_row(db: &Connection, id: i64) -> ApiResult<Option<TaskRow>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
    db.query_row(&sql, [id], task_from_sql)
        .optional()
        .map_err(ApiError::from_db)
}

pub(super) fn list_all(db: &Connection) -> ApiResult<Vec<TaskRow>> {
    query_rows(db, "ORDER BY id DESC")
}

pub(super) fn list_history(db: &Connection) -> ApiResult<Vec<TaskRow>> {
    query_rows(
        db,
        &format!("WHERE {HISTORY_STATUS_FILTER} ORDER BY updated_at DESC LIMIT 300"),
    )
}

pub(super) fn list_active_with_gopeed(db: &Connection) -> ApiResult<Vec<TaskRow>> {
    query_rows(
        db,
        "WHERE status IN ('running','queued') AND gopeed_id != ''",
    )
}

pub(super) fn list_unfinished_for_sync(db: &Connection) -> ApiResult<Vec<TaskRow>> {
    query_rows(
        db,
        "WHERE (gopeed_id != '' AND status NOT IN ('done','replaced')) OR (gopeed_id = '' AND status = 'queued')",
    )
}

pub(super) fn count_active(db: &Connection) -> ApiResult<i64> {
    db.query_row(
        "SELECT COUNT(*) FROM tasks WHERE status IN ('queued', 'running')",
        [],
        |row| row.get(0),
    )
    .map_err(ApiError::from_db)
}

pub(super) fn count_unfinished_engine(db: &Connection) -> ApiResult<i64> {
    db.query_row(
        "SELECT COUNT(*) FROM tasks WHERE status NOT IN ('done','replaced') AND (gopeed_id != '' OR (status IN ('queued','running') AND metadata LIKE '%\"pendingGopeed\"%'))",
        [],
        |row| row.get(0),
    )
    .map_err(ApiError::from_db)
}

pub(super) fn has_sync_work(db: &Connection) -> bool {
    db.query_row(
        "SELECT 1 FROM tasks WHERE status IN ('queued','running') AND (gopeed_id != '' OR metadata LIKE '%\"pendingGopeed\"%') LIMIT 1",
        [],
        |_r| Ok(1i64),
    )
    .is_ok()
}

pub(super) fn insert_queued(
    db: &Connection,
    source: &str,
    url: &str,
    target_dir: &str,
    metadata: &Value,
) -> ApiResult<i64> {
    let now = now_iso();
    db.execute(
        "INSERT INTO tasks (source, source_url, status, target_dir, metadata, created_at, updated_at)
         VALUES (?1, ?2, 'queued', ?3, ?4, ?5, ?6)",
        params![
            source,
            url,
            target_dir,
            serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string()),
            now,
            now,
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(db.last_insert_rowid())
}

pub(super) fn update_target_dir(db: &Connection, id: i64, target_dir: &str) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET target_dir = ?1 WHERE id = ?2",
        params![target_dir, id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn mark_gopeed_attached(db: &Connection, id: i64, gopeed_id: &str) -> ApiResult<()> {
    let row = read_row(db, id)?.ok_or_else(|| ApiError::not_found("任务不存在"))?;
    let mut metadata: Value = if row.metadata.is_empty() {
        json!({})
    } else {
        serde_json::from_str(&row.metadata)
            .map_err(|error| ApiError::internal(format!("任务元数据损坏: {error}")))?
    };
    let _ = metadata
        .as_object_mut()
        .ok_or_else(|| ApiError::internal("任务元数据格式错误"))?
        .remove("pendingGopeed");
    db.execute(
        "UPDATE tasks SET gopeed_id = ?1, status = 'queued', error = '', metadata = ?2, updated_at = ?3 WHERE id = ?4",
        params![gopeed_id, metadata.to_string(), now_iso(), id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn mark_pending(db: &Connection, id: i64, message: &str) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = 'queued', speed = 0, error = ?1, updated_at = ?2 WHERE id = ?3",
        params![message, now_iso(), id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn mark_error(db: &Connection, id: i64, error: &str) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = 'error', error = ?1, updated_at = ?2 WHERE id = ?3",
        params![error, now_iso(), id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn mark_status(db: &Connection, id: i64, status: &str) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![status, now_iso(), id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn mark_cookie_expired(db: &Connection, id: i64, message: &str) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = 'cookie_expired', speed = 0, error = ?1, updated_at = ?2 WHERE id = ?3",
        params![message, now_iso(), id],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn update_metadata(db: &Connection, id: i64, metadata: &Value) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET metadata = ?1 WHERE id = ?2",
        params![
            serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string()),
            id
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn update_sync_state(
    db: &Connection,
    id: i64,
    status: &str,
    progress: f64,
    speed: i64,
    finished_at: Option<&str>,
    error: &str,
) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = ?1, progress = ?2, speed = ?3,
            finished_at = COALESCE(?4, finished_at), error = ?5, updated_at = ?6
         WHERE id = ?7 AND (status != ?8 OR progress != ?9 OR speed != ?10 OR error != ?11)",
        params![
            status,
            progress,
            speed,
            finished_at,
            error,
            now_iso(),
            id,
            status,
            progress,
            speed,
            error
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn update_refreshed_uc(
    db: &Connection,
    id: i64,
    gopeed_id: &str,
    source_url: &str,
    metadata: &Value,
) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET gopeed_id = ?1, status = 'queued', error = '', source_url = ?2, metadata = ?3, updated_at = ?4 WHERE id = ?5",
        params![
            gopeed_id,
            source_url,
            serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string()),
            now_iso(),
            id
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn update_refresh_error(
    db: &Connection,
    id: i64,
    status: &str,
    error: &str,
    metadata: &Value,
) -> ApiResult<()> {
    db.execute(
        "UPDATE tasks SET status = ?1, speed = 0, error = ?2, metadata = ?3, updated_at = ?4 WHERE id = ?5",
        params![
            status,
            error,
            serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string()),
            now_iso(),
            id
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn delete_by_id(db: &Connection, id: i64) -> ApiResult<()> {
    db.execute("DELETE FROM tasks WHERE id = ?1", [id])
        .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn clear_history(db: &Connection) -> ApiResult<i64> {
    db.execute(
        &format!("DELETE FROM tasks WHERE {HISTORY_STATUS_FILTER}"),
        [],
    )
    .map(|n| n as i64)
    .map_err(ApiError::from_db)
}

pub(super) fn migrate_task_paths_in_tx(
    tx: &Transaction<'_>,
    old_root: &str,
    to: &Path,
) -> ApiResult<()> {
    let task_paths = {
        let mut stmt = tx
            .prepare("SELECT id, target_dir, source_url FROM tasks")
            .map_err(ApiError::from_db)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(ApiError::from_db)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(ApiError::from_db)?
    };
    for (id, path, source_url) in task_paths {
        if let Some(relative) = relative_suffix(old_root, &path) {
            tx.execute(
                "UPDATE tasks SET target_dir = ?1 WHERE id = ?2",
                params![norm_path(&to.join(relative)), id],
            )
            .map_err(ApiError::from_db)?;
        }
        if source_url.starts_with("file:") {
            let source = url::Url::parse(&source_url)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .ok_or_else(|| ApiError::bad_request("任务中的本地种子路径不合法"))?;
            if let Some(relative) = relative_suffix(old_root, &norm_path(&source)) {
                let next = url::Url::from_file_path(to.join(relative))
                    .map_err(|_| ApiError::bad_request("迁移后的种子路径不合法"))?;
                tx.execute(
                    "UPDATE tasks SET source_url = ?1 WHERE id = ?2",
                    params![next.as_str(), id],
                )
                .map_err(ApiError::from_db)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::db::open_db;
    use crate::backend::util::random_u64;

    #[test]
    fn history_listing_and_clear_share_eligibility_but_only_listing_is_limited() {
        let db = open_db(Path::new(":memory:")).unwrap();
        let statuses = [
            "done",
            "error",
            "cookie_expired",
            "replaced",
            "queued",
            "running",
            "paused",
            "legacy",
        ];
        for (offset, status) in statuses.iter().enumerate() {
            let count = if offset < 4 { 76 } else { 1 };
            for index in 0..count {
                let id = offset * 100 + index;
                db.execute(
                    "INSERT INTO tasks (id, status, created_at, updated_at) VALUES (?1, ?2, '', ?3)",
                    params![id, status, format!("{id:03}")],
                )
                .unwrap();
            }
        }
        let history = list_history(&db).unwrap();
        assert_eq!(history.len(), 300);
        assert_eq!(history.first().unwrap().id, 375);
        assert_eq!(history.last().unwrap().id, 4);
        assert_eq!(clear_history(&db).unwrap(), 304);
        let remaining: Vec<_> = list_all(&db)
            .unwrap()
            .into_iter()
            .map(|row| row.status)
            .collect();
        assert_eq!(remaining, ["legacy", "paused", "running", "queued"]);
    }

    #[test]
    fn crud_counts_and_history_work() {
        let dir = std::env::temp_dir().join(format!(
            "folder-drive-tasks-store-{}-{}",
            std::process::id(),
            random_u64()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_db(&dir.join("test.db")).unwrap();
        let id = insert_queued(
            &conn,
            "url",
            "https://example.com/a.zip",
            "C:/dl",
            &json!({}),
        )
        .unwrap();
        assert_eq!(count_active(&conn).unwrap(), 1);
        assert_eq!(count_unfinished_engine(&conn).unwrap(), 0);
        mark_gopeed_attached(&conn, id, "gid-1").unwrap();
        assert_eq!(count_unfinished_engine(&conn).unwrap(), 1);
        assert!(has_sync_work(&conn));

        update_sync_state(
            &conn,
            id,
            "done",
            100.0,
            0,
            Some("2026-01-01T00:00:00.000Z"),
            "",
        )
        .unwrap();
        assert_eq!(count_active(&conn).unwrap(), 0);
        assert_eq!(list_history(&conn).unwrap().len(), 1);
        assert_eq!(clear_history(&conn).unwrap(), 1);
        assert!(list_all(&conn).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
