//! SQLite 打开、锁获取与建表。
//! 文件系统为事实源，files 表只存派生缓存；tasks 表为任务记录；settings 表为应用设置。

use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;

use super::error::{ApiError, ApiResult};

/// 统一获取数据库连接锁，避免业务代码中散落 `.lock().unwrap()`。
pub fn lock_db(db: &Mutex<Connection>) -> ApiResult<MutexGuard<'_, Connection>> {
    db.lock().map_err(|_| ApiError::internal("数据库繁忙"))
}

pub fn open_db(file: &std::path::Path) -> ApiResult<Connection> {
    if let Some(parent) = file.parent().filter(|path| !path.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|err| ApiError::from_io(&err))?;
    }
    let db = Connection::open(file).map_err(ApiError::from_db)?;
    db.pragma_update(None, "journal_mode", "WAL")
        .map_err(ApiError::from_db)?;
    db.pragma_update(None, "foreign_keys", "ON")
        .map_err(ApiError::from_db)?;
    db.execute_batch(
        r#"
    CREATE TABLE IF NOT EXISTS files (
      id         INTEGER PRIMARY KEY AUTOINCREMENT,
      name       TEXT NOT NULL,
      parent_id  INTEGER REFERENCES files(id) ON DELETE CASCADE,
      is_dir     INTEGER NOT NULL DEFAULT 0,
      path       TEXT NOT NULL UNIQUE,
      size       INTEGER NOT NULL DEFAULT 0,
      mime       TEXT NOT NULL DEFAULT '',
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_files_parent ON files(parent_id);

    CREATE TABLE IF NOT EXISTS tasks (
      id          INTEGER PRIMARY KEY AUTOINCREMENT,
      gopeed_id   TEXT NOT NULL DEFAULT '',
      source      TEXT NOT NULL DEFAULT 'url',
      source_url  TEXT NOT NULL DEFAULT '',
      status      TEXT NOT NULL DEFAULT 'queued',
      progress    REAL NOT NULL DEFAULT 0,
      speed       INTEGER NOT NULL DEFAULT 0,
      error       TEXT NOT NULL DEFAULT '',
      target_dir  TEXT NOT NULL DEFAULT '',
      metadata    TEXT NOT NULL DEFAULT '',
      created_at  TEXT NOT NULL,
      updated_at  TEXT NOT NULL,
      finished_at TEXT
    );

    CREATE TABLE IF NOT EXISTS settings (
      key        TEXT PRIMARY KEY,
      value      TEXT NOT NULL DEFAULT '',
      updated_at TEXT NOT NULL
    );
    "#,
    )
    .map_err(ApiError::from_db)?;
    // 旧库迁移：tasks 表补 metadata 列
    let has_metadata: bool = db
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'metadata'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|c| c > 0)
        .map_err(ApiError::from_db)?;
    if !has_metadata {
        db.execute(
            "ALTER TABLE tasks ADD COLUMN metadata TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(ApiError::from_db)?;
    }
    Ok(db)
}
