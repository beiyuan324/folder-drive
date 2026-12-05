//! 文件服务：文件系统为事实源，SQLite 只存元数据缓存。
//! 唯一拥有 `files` 表读写职责。

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::models::{FileDto, ParentRef, TreeNode};
use crate::backend::util::{
    assert_inside, basename_of, canonical_path, is_valid_filename, mime_of, move_path, norm_path,
    now_iso, random_u64, relative_suffix, replace_windows_reserved_chars, scan_dir, unique_path,
    walk_files,
};
use crate::backend::winutil::move_to_recycle_bin;

const FILE_COLUMNS: &str = "id, name, parent_id, is_dir, path, size, mime, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct FileRow {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub is_dir: bool,
    pub path: String,
    pub size: i64,
    pub mime: String,
    pub created_at: String,
    pub updated_at: String,
}

impl FileRow {
    pub fn dto(&self) -> FileDto {
        FileDto {
            id: self.id,
            name: self.name.clone(),
            parent_id: self.parent_id,
            is_dir: self.is_dir,
            path: self.path.clone(),
            size: self.size,
            mime: self.mime.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
        }
    }
}

fn io_error(err: std::io::Error) -> ApiError {
    ApiError::from_io(&err)
}

pub(super) fn clear_index_in_tx(tx: &Transaction<'_>) -> ApiResult<()> {
    tx.execute("DELETE FROM files", [])
        .map_err(ApiError::from_db)?;
    Ok(())
}

pub(super) fn rebase_paths_in_tx(tx: &Transaction<'_>, old_root: &str, to: &Path) -> ApiResult<()> {
    let rows = {
        let mut stmt = tx
            .prepare("SELECT id, path FROM files")
            .map_err(ApiError::from_db)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(ApiError::from_db)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(ApiError::from_db)?
    };
    for (id, path) in rows {
        if let Some(relative) = relative_suffix(old_root, &path) {
            tx.execute(
                "UPDATE files SET path = ?1 WHERE id = ?2",
                params![norm_path(&to.join(relative)), id],
            )
            .map_err(ApiError::from_db)?;
        }
    }
    Ok(())
}

pub fn get_row(db: &Connection, id: i64) -> Option<FileRow> {
    let sql = format!("SELECT {FILE_COLUMNS} FROM files WHERE id = ?1");
    db.query_row(&sql, [id], row_from_sql)
        .optional()
        .ok()
        .flatten()
}

fn row_from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        id: row.get(0)?,
        name: row.get(1)?,
        parent_id: row.get(2)?,
        is_dir: row.get::<_, i64>(3)? != 0,
        path: row.get(4)?,
        size: row.get(5)?,
        mime: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub fn child_rows(db: &Connection, parent: &ParentRef) -> ApiResult<Vec<FileRow>> {
    let mut out = Vec::new();
    let mut stmt = match parent {
        ParentRef::Root => db
            .prepare(&format!(
                "SELECT {FILE_COLUMNS} FROM files WHERE parent_id IS NULL"
            ))
            .map_err(ApiError::from_db)?,
        ParentRef::Id(_id) => db
            .prepare(&format!(
                "SELECT {FILE_COLUMNS} FROM files WHERE parent_id = ?1"
            ))
            .map_err(ApiError::from_db)?,
        ParentRef::Invalid => return Err(ApiError::not_found("目录不存在")),
    };
    let rows = match parent {
        ParentRef::Root => stmt.query_map([], row_from_sql),
        ParentRef::Id(id) => stmt.query_map([id], row_from_sql),
        ParentRef::Invalid => unreachable!(),
    }
    .map_err(ApiError::from_db)?;
    for row in rows {
        out.push(row.map_err(ApiError::from_db)?);
    }
    Ok(out)
}

/// 由 id 解析磁盘绝对路径；仅根目录可自动创建。
pub fn resolve_dir_path(db: &Connection, storage: &Path, parent: &ParentRef) -> ApiResult<PathBuf> {
    let path = match parent {
        ParentRef::Root => storage.to_path_buf(),
        ParentRef::Id(id) => {
            let row = get_row(db, *id);
            if row.as_ref().map(|r| r.is_dir).unwrap_or(false) {
                PathBuf::from(row.unwrap().path)
            } else {
                return Err(ApiError::not_found("目录不存在"));
            }
        }
        ParentRef::Invalid => return Err(ApiError::not_found("目录不存在")),
    };
    if matches!(parent, ParentRef::Root) {
        std::fs::create_dir_all(&path).map_err(io_error)?;
    }
    assert_inside(storage, &path)?;
    if !matches!(parent, ParentRef::Root) {
        let metadata = std::fs::metadata(&path).map_err(io_error)?;
        if !metadata.is_dir() {
            return Err(ApiError::not_found("目录不存在"));
        }
    }
    Ok(path)
}

/// 列目录：扫描磁盘并同步缓存。
pub fn list_dir(
    db: &Mutex<Connection>,
    storage: &Path,
    parent: &ParentRef,
) -> ApiResult<Vec<FileDto>> {
    let dir_path = {
        let conn = lock_db(db)?;
        resolve_dir_path(&conn, storage, parent)?
    };
    if !dir_path.exists() {
        let conn = lock_db(db)?;
        prune_missing(&conn, &dir_path);
        return Ok(Vec::new());
    }

    let offline = norm_path(&storage.join("offline"));
    let entries = scan_dir(&dir_path)
        .map_err(io_error)?
        .into_iter()
        .filter(|entry| norm_path(&dir_path.join(&entry.name)) != offline)
        .collect::<Vec<_>>();
    let mut conn = lock_db(db)?;
    if let ParentRef::Id(id) = parent {
        if !get_row(&conn, *id).is_some_and(|row| row.path == norm_path(&dir_path)) {
            return Err(ApiError::bad_request("目录已变更，请刷新后重试"));
        }
    }
    let tx = conn.transaction().map_err(ApiError::from_db)?;
    let db = &tx;
    let existing = child_rows(db, parent)?;
    let parent_id = parent.as_option()?;
    let mut upsert = db
        .prepare(
            "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(path) DO UPDATE SET
               name = excluded.name,
               is_dir = excluded.is_dir,
               size = excluded.size,
               mime = excluded.mime,
               updated_at = excluded.updated_at
             WHERE files.name != excluded.name
                OR files.is_dir != excluded.is_dir
                OR files.size != excluded.size
                OR files.mime != excluded.mime",
        )
        .map_err(ApiError::from_db)?;
    let ts = now_iso();
    for entry in &entries {
        let path = dir_path.join(&entry.name);
        let db_path = norm_path(&path);
        let mime = if entry.is_dir {
            ""
        } else {
            mime_of(&entry.name)
        };
        upsert
            .execute(params![
                entry.name,
                parent_id,
                if entry.is_dir { 1 } else { 0 },
                db_path,
                entry.size as i64,
                mime,
                ts,
                ts,
            ])
            .map_err(ApiError::from_db)?;
    }
    drop(upsert);

    let entry_paths: HashSet<String> = entries
        .iter()
        .map(|entry| norm_path(&dir_path.join(&entry.name)))
        .collect();
    // FK ON DELETE CASCADE 会同时清掉缺失目录的递归后代。
    let mut delete = db
        .prepare("DELETE FROM files WHERE id = ?1")
        .map_err(ApiError::from_db)?;
    for row in existing {
        if !entry_paths.contains(&row.path) {
            delete.execute([row.id]).map_err(ApiError::from_db)?;
        }
    }
    drop(delete);
    let result = child_rows(db, parent)?
        .into_iter()
        .map(|r| r.dto())
        .collect();
    tx.commit().map_err(ApiError::from_db)?;
    Ok(result)
}

fn prune_missing(db: &Connection, dir_path: &Path) {
    let dir = norm_path(dir_path);
    let like = format!("{dir}/%");
    let rows = db
        .prepare("SELECT id, path FROM files WHERE path = ?1 OR path LIKE ?2")
        .and_then(|mut stmt| {
            stmt.query_map(params![dir, like], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map(|mapped| mapped.filter_map(Result::ok).collect::<Vec<_>>())
        })
        .unwrap_or_default();
    for (id, path) in rows {
        if !Path::new(&path).exists() {
            let _ = db.execute("DELETE FROM files WHERE id = ?1", [id]);
        }
    }
}

pub fn mkdir(
    db: &Connection,
    storage: &Path,
    name: &str,
    parent: &ParentRef,
) -> ApiResult<FileDto> {
    let parent_path = resolve_dir_path(db, storage, parent)?;
    if !is_valid_filename(name) {
        return Err(ApiError::bad_request("目录名不合法"));
    }
    let dir_path = unique_path(&parent_path.join(name));
    std::fs::create_dir(&dir_path).map_err(io_error)?;
    let pid = parent.as_option()?;
    let ts = now_iso();
    let path = norm_path(&dir_path);
    let actual_name = dir_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string());
    db.execute(
        "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
         VALUES (?1, ?2, 1, ?3, 0, '', ?4, ?5)",
        params![actual_name, pid, path, ts, ts],
    )
    .map_err(ApiError::from_db)?;
    get_row(db, db.last_insert_rowid())
        .map(|r| r.dto())
        .ok_or_else(|| ApiError::internal("目录登记失败"))
}

#[derive(Debug, Clone)]
pub struct RenamePatch {
    pub name: Option<String>,
    /// None = 未提供 parent；Some(None) = 根目录；Some(Some(id)) = 指定目录
    pub parent: Option<Option<i64>>,
}

pub fn rename(
    db: &mut Connection,
    storage: &Path,
    id: i64,
    patch: RenamePatch,
) -> ApiResult<FileDto> {
    let row = get_row(db, id).ok_or_else(|| ApiError::not_found("文件不存在"))?;
    assert_inside(storage, Path::new(&row.path))?;
    let mut target_dir = PathBuf::from(
        Path::new(&row.path)
            .parent()
            .unwrap_or_else(|| Path::new(".")),
    );
    if let Some(parent) = patch.parent {
        if row.is_dir {
            if let Some(parent_id) = parent {
                let descendants = collect_descendants(db, row.id)?;
                if parent_id == row.id
                    || descendants.iter().any(|(desc_id, _)| *desc_id == parent_id)
                {
                    return Err(ApiError::bad_request("不能移动到自身或其子目录"));
                }
            }
        }
        let parent_ref = match parent {
            Some(parent_id) => ParentRef::Id(parent_id),
            None => ParentRef::Root,
        };
        target_dir = resolve_dir_path(db, storage, &parent_ref)?;
    }
    let name = patch.name.unwrap_or_else(|| row.name.clone());
    if !is_valid_filename(&name) {
        return Err(ApiError::bad_request("名称不合法"));
    }
    let requested_path = target_dir.join(&name);
    assert_inside(storage, &requested_path)?;
    if norm_path(&requested_path) == row.path {
        return Ok(row.dto());
    }
    let new_path = if norm_path(&requested_path).eq_ignore_ascii_case(&row.path) {
        requested_path
    } else {
        unique_path(&requested_path)
    };
    let actual_name = new_path.file_name().unwrap().to_string_lossy().to_string();
    let new_db_path = norm_path(&new_path);
    let new_parent = match patch.parent {
        None => row.parent_id,
        Some(None) => None,
        Some(Some(parent_id)) => Some(parent_id),
    };
    let descendants = if row.is_dir && row.path != new_db_path {
        collect_descendants(db, row.id)?
    } else {
        Vec::new()
    };
    let tx = db.transaction().map_err(ApiError::from_db)?;
    tx.execute(
        "UPDATE files SET name = ?1, parent_id = ?2, path = ?3, updated_at = ?4 WHERE id = ?5",
        params![actual_name, new_parent, new_db_path, now_iso(), row.id],
    )
    .map_err(ApiError::from_db)?;
    for (desc_id, desc_path) in descendants {
        if let Some(relative) = desc_path.strip_prefix(&row.path) {
            let child_path = format!("{}{}", new_db_path, relative);
            tx.execute(
                "UPDATE files SET path = ?1 WHERE id = ?2",
                params![child_path, desc_id],
            )
            .map_err(ApiError::from_db)?;
        }
    }
    std::fs::rename(Path::new(&row.path), &new_path).map_err(io_error)?;
    if let Err(error) = tx.commit() {
        let mut error = ApiError::from_db(error);
        let original = Path::new(&row.path);
        let same_path = new_db_path.eq_ignore_ascii_case(&row.path);
        if (!same_path && original.exists()) || std::fs::rename(&new_path, original).is_err() {
            error.message.push_str(&format!(
                "；未能恢复原路径，文件当前位于 {}",
                new_path.display()
            ));
        }
        return Err(error);
    }
    get_row(db, row.id)
        .map(|r| r.dto())
        .ok_or_else(|| ApiError::internal("文件登记失败"))
}

fn collect_descendants(db: &Connection, id: i64) -> ApiResult<Vec<(i64, String)>> {
    let mut result = Vec::new();
    let mut stmt = db
        .prepare("SELECT id, path FROM files WHERE parent_id = ?1")
        .map_err(ApiError::from_db)?;
    let rows = stmt
        .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(ApiError::from_db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::from_db)?;
    drop(stmt);
    for (child_id, path) in rows {
        result.push((child_id, path));
        result.extend(collect_descendants(db, child_id)?);
    }
    Ok(result)
}

fn busy_io(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
    ) || matches!(err.raw_os_error(), Some(16 | 32 | 33))
}

fn remove_permanently(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// 删除文件/目录：优先进回收站，回收站失败时永久删除。
/// db 只在 await 前后短暂加锁，避免不可 Send 的 rusqlite 引用跨 await。
pub async fn remove(db: &Mutex<Connection>, storage: &Path, id: i64) -> ApiResult<()> {
    let row = {
        let conn = lock_db(db)?;
        get_row(&conn, id).ok_or_else(|| ApiError::not_found("文件不存在"))?
    };
    assert_inside(storage, Path::new(&row.path))?;
    if move_to_recycle_bin(Path::new(&row.path)).await.is_err() {
        if let Err(err) = remove_permanently(Path::new(&row.path)) {
            if busy_io(&err) {
                tokio::time::sleep(Duration::from_millis(300)).await;
                if let Err(err2) = remove_permanently(Path::new(&row.path)) {
                    if busy_io(&err2) {
                        return Err(ApiError {
                            status: 400,
                            message: "文件正被占用（可能正在预览或下载中），请稍后重试".to_string(),
                            kind: None,
                        });
                    }
                    return Err(io_error(err2));
                }
            } else {
                return Err(io_error(err));
            }
        }
    }
    let conn = lock_db(db)?;
    conn.execute("DELETE FROM files WHERE id = ?1", [row.id])
        .map_err(ApiError::from_db)?;
    Ok(())
}

/// 上传文件落盘并登记。跨卷时支持复制+删除。
pub fn register_upload(
    db: &Connection,
    storage: &Path,
    parent: &ParentRef,
    tmp_path: &Path,
    original_name: &str,
) -> ApiResult<FileDto> {
    let parent_path = resolve_dir_path(db, storage, parent)?;
    let original_name = basename_of(original_name);
    let dest = unique_path(&parent_path.join(&original_name));
    assert_inside(storage, &dest)?;
    move_path(tmp_path, &dest).map_err(io_error)?;
    let stat = std::fs::metadata(&dest).map_err(io_error)?;
    let pid = parent.as_option()?;
    let ts = now_iso();
    db.execute(
        "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
         VALUES (?1, ?2, 0, ?3, ?4, ?5, ?6, ?7)",
        params![
            dest.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(original_name),
            pid,
            norm_path(&dest),
            stat.len() as i64,
            mime_of(&dest.to_string_lossy()),
            ts,
            ts,
        ],
    )
    .map_err(ApiError::from_db)?;
    get_row(db, db.last_insert_rowid())
        .map(|r| r.dto())
        .ok_or_else(|| ApiError::internal("文件登记失败"))
}

pub fn search(db: &Connection, query: &str, limit: i64) -> ApiResult<Vec<FileDto>> {
    let like = format!("%{query}%");
    let mut stmt = db
        .prepare(&format!(
            "SELECT {FILE_COLUMNS} FROM files WHERE name LIKE ?1 ORDER BY is_dir DESC, name LIMIT ?2"
        ))
        .map_err(ApiError::from_db)?;
    let rows = stmt
        .query_map(params![like, limit], row_from_sql)
        .map_err(ApiError::from_db)?;
    rows.map(|row| row.map(|r| r.dto()).map_err(ApiError::from_db))
        .collect()
}

pub fn tree(db: &Connection) -> ApiResult<Vec<TreeNode>> {
    let mut stmt = db
        .prepare("SELECT id, name, path, parent_id FROM files WHERE is_dir = 1 ORDER BY name")
        .map_err(ApiError::from_db)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(ApiError::from_db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::from_db)?;
    drop(stmt);
    type Children = HashMap<Option<i64>, Vec<(i64, String, String)>>;
    let mut children = Children::new();
    for (id, name, path, parent) in rows {
        children.entry(parent).or_default().push((id, name, path));
    }
    fn build(parent: Option<i64>, children: &mut Children) -> Vec<TreeNode> {
        children
            .remove(&parent)
            .unwrap_or_default()
            .into_iter()
            .map(|(id, name, path)| TreeNode {
                id,
                name,
                path,
                children: build(Some(id), children),
            })
            .collect()
    }
    Ok(build(None, &mut children))
}

pub fn ancestors(db: &Connection, id: i64) -> ApiResult<Option<Vec<FileDto>>> {
    let mut out = Vec::new();
    let mut row = get_row(db, id);
    if row.is_none() {
        return Ok(None);
    }
    while let Some(current) = row {
        let parent_id = current.parent_id;
        out.push(current.dto());
        row = parent_id.and_then(|parent| get_row(db, parent));
    }
    out.reverse();
    Ok(Some(out))
}

/// 任务完成后登记文件时使用：确保父链存在并 upsert 文件行。
pub fn upsert_file_row(
    db: &Connection,
    storage: &Path,
    initial_parent_id: Option<i64>,
    abs_path: &Path,
) -> ApiResult<()> {
    let stat = std::fs::metadata(abs_path).map_err(io_error)?;
    upsert_file_row_with_metadata(db, storage, initial_parent_id, abs_path, &stat)
}

fn upsert_file_row_with_metadata(
    db: &Connection,
    storage: &Path,
    initial_parent_id: Option<i64>,
    abs_path: &Path,
    stat: &std::fs::Metadata,
) -> ApiResult<()> {
    let db_path = norm_path(abs_path);
    let mut parent_id = initial_parent_id;
    let storage_norm = norm_path(storage);
    let parent_dir = abs_path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(relative) = relative_suffix(&storage_norm, &norm_path(parent_dir)) {
        if !relative.is_empty() {
            let mut current = storage.to_path_buf();
            for part in relative.split('/').filter(|part| !part.is_empty()) {
                current.push(part);
                let current_norm = norm_path(&current);
                let existing: Option<i64> = db
                    .query_row(
                        "SELECT id FROM files WHERE path = ?1",
                        [&current_norm],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(ApiError::from_db)?;
                parent_id = if let Some(existing) = existing {
                    Some(existing)
                } else {
                    let ts = now_iso();
                    db.execute(
                        "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
                         VALUES (?1, ?2, 1, ?3, 0, '', ?4, ?5)",
                        params![part, parent_id, current_norm, ts, ts],
                    )
                    .map_err(ApiError::from_db)?;
                    Some(db.last_insert_rowid())
                };
            }
        }
    }
    let name = abs_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ts = now_iso();
    db.execute(
        "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(path) DO UPDATE SET
           name = excluded.name, is_dir = excluded.is_dir, size = excluded.size,
           mime = excluded.mime, updated_at = excluded.updated_at",
        params![
            name,
            parent_id,
            if stat.is_dir() { 1 } else { 0 },
            db_path,
            if stat.is_dir() { 0 } else { stat.len() as i64 },
            if stat.is_dir() { "" } else { mime_of(&db_path) },
            ts,
            ts,
        ],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct RegistrationMove {
    source: PathBuf,
    destination: PathBuf,
}

fn save_registration_journal(
    journal: &Path,
    storage: &Path,
    target: &Path,
    planned: &[(PathBuf, PathBuf)],
) -> ApiResult<()> {
    let moves = planned
        .iter()
        .map(|(source, destination)| {
            Ok(RegistrationMove {
                source: source
                    .strip_prefix(target)
                    .map_err(|_| ApiError::internal("下载文件不在任务暂存目录内"))?
                    .to_path_buf(),
                destination: destination
                    .strip_prefix(storage)
                    .map_err(|_| ApiError::internal("登记目标不在存储目录内"))?
                    .to_path_buf(),
            })
        })
        .collect::<ApiResult<Vec<_>>>()?;
    let temp = journal.with_extension(format!("tmp-{}", random_u64()));
    let result = (|| -> ApiResult<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(io_error)?;
        serde_json::to_writer(&mut file, &moves)
            .map_err(|err| ApiError::internal(format!("保存登记恢复记录失败: {err}")))?;
        file.flush().map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        drop(file);
        std::fs::rename(&temp, journal).map_err(io_error)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

fn recover_registration(storage: &Path, target: &Path, journal: &Path) -> ApiResult<()> {
    if !journal.try_exists().map_err(io_error)? {
        return Ok(());
    }
    assert_inside(storage, journal)?;
    let journal_meta = std::fs::symlink_metadata(journal).map_err(io_error)?;
    if !journal_meta.is_file() || crate::backend::winutil::is_symlink_or_reparse(&journal_meta) {
        return Err(ApiError::internal("下载登记恢复记录无效"));
    }
    let file = std::fs::File::open(journal).map_err(io_error)?;
    let moves: Vec<RegistrationMove> = serde_json::from_reader(file)
        .map_err(|err| ApiError::internal(format!("下载登记恢复记录损坏: {err}")))?;
    let mut paths = Vec::new();
    for entry in moves {
        let valid = |path: &Path| {
            !path.as_os_str().is_empty()
                && path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
        };
        if !valid(&entry.source)
            || !valid(&entry.destination)
            || entry.destination.components().next().is_some_and(|part| {
                part.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("offline")
            })
        {
            return Err(ApiError::internal("下载登记恢复记录包含非法路径"));
        }
        let source = target.join(entry.source);
        let destination = storage.join(entry.destination);
        assert_inside(target, &source)?;
        assert_inside(storage, &destination)?;
        paths.push((source, destination));
    }
    for (source, destination) in paths.iter().rev() {
        let source_exists = source.try_exists().map_err(io_error)?;
        let destination_exists = destination.try_exists().map_err(io_error)?;
        for path in [source, destination]
            .into_iter()
            .filter(|path| path.exists())
        {
            let metadata = std::fs::symlink_metadata(path).map_err(io_error)?;
            if !metadata.is_file() || crate::backend::winutil::is_symlink_or_reparse(&metadata) {
                return Err(ApiError::internal(format!(
                    "下载登记恢复路径不是普通文件: {}",
                    path.display()
                )));
            }
        }
        match (source_exists, destination_exists) {
            (true, false) => {}
            (false, true) => move_path(destination, source).map_err(io_error)?,
            _ => {
                return Err(ApiError::internal(format!(
                    "下载登记恢复遇到冲突，请检查 {} 和 {}",
                    source.display(),
                    destination.display()
                )))
            }
        }
    }
    for (_, destination) in paths {
        let mut parent = destination.parent();
        while let Some(directory) = parent.filter(|directory| *directory != storage) {
            let _ = std::fs::remove_dir(directory);
            parent = directory.parent();
        }
    }
    std::fs::remove_file(journal).map_err(io_error)?;
    Ok(())
}

/// 离线任务完成后将 `target_dir` 中的文件移动并登记到文件树。
/// 单文件挂在根目录，多文件保留目录结构；完成后清理暂存目录。
pub fn register_completed_download(
    db: &mut Connection,
    storage: &Path,
    task_id: i64,
    target_dir: &str,
    task_name: &str,
    finalize: impl FnOnce(&Transaction<'_>) -> ApiResult<()>,
) -> ApiResult<()> {
    let target = PathBuf::from(target_dir);
    let expected = storage.join("offline").join(format!("task-{task_id}"));
    if !norm_path(&target).eq_ignore_ascii_case(&norm_path(&expected)) {
        return Err(ApiError::bad_request("任务暂存路径不匹配，拒绝登记文件"));
    }
    assert_inside(storage, &target)?;
    let actual_storage = canonical_path(storage).map_err(io_error)?;
    let actual_offline = canonical_path(&storage.join("offline")).map_err(io_error)?;
    let actual_target = canonical_path(&target).map_err(io_error)?;
    if actual_offline.parent() != Some(actual_storage.as_path())
        || actual_target.parent() != Some(actual_offline.as_path())
        || actual_target.file_name() != target.file_name()
    {
        return Err(ApiError::bad_request("非法任务暂存路径"));
    }
    let journal = storage
        .join("offline")
        .join(format!(".task-{task_id}.registration"));
    recover_registration(storage, &target, &journal)?;
    let (files, _) = walk_files(&target).map_err(io_error)?;
    let mut journal_written = false;
    let result = (|| -> ApiResult<()> {
        let tx = db.transaction().map_err(ApiError::from_db)?;
        let db = &tx;
        let mut planned = Vec::new();
        if !files.is_empty() {
            let single = files.len() == 1
                && norm_path(files[0].parent().unwrap_or_else(|| Path::new("."))) == target_dir;
            if single {
                let dest = unique_path(&storage.join(files[0].file_name().unwrap_or_default()));
                let root_id: Option<i64> = db
                    .query_row(
                        "SELECT id FROM files WHERE path = ?1",
                        [norm_path(storage)],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(ApiError::from_db)?;
                let metadata = std::fs::metadata(&files[0]).map_err(io_error)?;
                upsert_file_row_with_metadata(db, storage, root_id, &dest, &metadata)?;
                planned.push((files[0].clone(), dest));
            } else {
                let mut clean_name = if task_name.is_empty() {
                    format!("任务-{task_id}")
                } else {
                    replace_windows_reserved_chars(task_name)
                };
                if clean_name.is_empty() {
                    clean_name = format!("任务-{task_id}");
                }
                let final_dir = unique_dir(db, storage, &clean_name)?;
                let ts = now_iso();
                db.execute(
                    "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at)
                     VALUES (?1, NULL, 1, ?2, 0, '', ?3, ?4)",
                    params![
                        final_dir
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                        norm_path(&final_dir),
                        ts,
                        ts
                    ],
                )
                .map_err(ApiError::from_db)?;
                for source in files {
                    let relative = source
                        .strip_prefix(&target)
                        .map_err(|_| ApiError::internal("下载文件不在任务暂存目录内"))?;
                    let dest = final_dir.join(relative);
                    let metadata = std::fs::metadata(&source).map_err(io_error)?;
                    upsert_file_row_with_metadata(db, storage, None, &dest, &metadata)?;
                    planned.push((source, dest));
                }
            }
        }
        if !planned.is_empty() {
            save_registration_journal(&journal, storage, &target, &planned)?;
            journal_written = true;
            for (source, dest) in planned {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(io_error)?;
                }
                move_path(&source, &dest).map_err(io_error)?;
            }
        }
        finalize(&tx)?;
        tx.commit().map_err(ApiError::from_db)?;
        Ok(())
    })();
    if let Err(mut err) = result {
        if journal_written {
            if let Err(error) = recover_registration(storage, &target, &journal) {
                err.message
                    .push_str(&format!("；下载登记恢复失败: {}", error.message));
            }
        }
        return Err(err);
    }
    if journal_written {
        if let Err(error) = std::fs::remove_file(&journal) {
            eprintln!("[folder-drive] 清理下载登记恢复记录失败: {error}");
        }
    }
    if let Ok((remaining, directories)) = walk_files(&target) {
        if remaining.is_empty() {
            for directory in directories {
                let _ = std::fs::remove_dir(directory);
            }
        }
    }
    Ok(())
}

fn unique_dir(db: &Connection, storage: &Path, name: &str) -> ApiResult<PathBuf> {
    let mut candidate = storage.join(name);
    let mut i = 1;
    loop {
        let path = norm_path(&candidate);
        let exists: bool = db
            .query_row("SELECT 1 FROM files WHERE path = ?1", [&path], |_r| {
                Ok(true)
            })
            .optional()
            .map_err(ApiError::from_db)?
            .unwrap_or(false);
        if !exists && !candidate.exists() {
            return Ok(candidate);
        }
        candidate = storage.join(format!("{name} ({i})"));
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::db::open_db;
    use crate::backend::util::random_u64;

    fn temp_env(tag: &str) -> (PathBuf, PathBuf, Connection) {
        let base = std::env::temp_dir().join(format!(
            "folder-drive-files-{tag}-{}-{}",
            std::process::id(),
            random_u64()
        ));
        let storage = base.join("storage");
        std::fs::create_dir_all(&storage).unwrap();
        let conn = open_db(&base.join("test.db")).unwrap();
        (base, storage, conn)
    }

    #[test]
    fn mkdir_rename_list_and_register_download() {
        let (base, storage, mut conn) = temp_env("crud");
        let dir_a = mkdir(&conn, &storage, "docs", &ParentRef::Root).unwrap();
        let dir_a_dup = mkdir(&conn, &storage, "docs", &ParentRef::Root).unwrap();
        assert_eq!(dir_a_dup.name, "docs (1)");

        let sub = mkdir(&conn, &storage, "sub", &ParentRef::Id(dir_a.id)).unwrap();
        assert_eq!(sub.parent_id, Some(dir_a.id));

        // 不允许将目录移入自身或子目录
        assert!(rename(
            &mut conn,
            &storage,
            dir_a.id,
            RenamePatch {
                name: None,
                parent: Some(Some(sub.id)),
            }
        )
        .is_err());

        // 改名后子孙路径同步更新
        let renamed = rename(
            &mut conn,
            &storage,
            dir_a.id,
            RenamePatch {
                name: Some("docs-new".to_string()),
                parent: None,
            },
        )
        .unwrap();
        assert_eq!(renamed.name, "docs-new");
        let updated_sub = get_row(&conn, sub.id).unwrap();
        assert!(updated_sub.path.ends_with("/docs-new/sub"));

        // 下载任务单文件登记
        let staging = storage.join("offline").join("task-99");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("hello.txt"), b"world").unwrap();
        register_completed_download(
            &mut conn,
            &storage,
            99,
            &norm_path(&staging),
            "hello",
            |_| Ok(()),
        )
        .unwrap();
        assert!(storage.join("hello.txt").exists());
        assert!(!search(&conn, "hello.txt", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn completed_task_rejects_storage_root_as_staging_directory() {
        let (base, storage, mut conn) = temp_env("invalid-staging");
        let existing = storage.join("existing.txt");
        std::fs::write(&existing, b"keep").unwrap();
        assert!(register_completed_download(
            &mut conn,
            &storage,
            9,
            &norm_path(&storage),
            "task",
            |_| Ok(())
        )
        .is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn completed_task_rejects_junction_as_staging_directory() {
        let (base, storage, mut conn) = temp_env("staging-junction");
        let source = storage.join("keep");
        let offline = storage.join("offline");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&offline).unwrap();
        std::fs::write(source.join("data.txt"), b"keep").unwrap();
        let staging = offline.join("task-3");
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&staging)
            .arg(&source)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(register_completed_download(
            &mut conn,
            &storage,
            3,
            &norm_path(&staging),
            "task",
            |_| Ok(())
        )
        .is_err());
        assert_eq!(std::fs::read(source.join("data.txt")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    #[ignore = "本地目录树性能对照实验"]
    fn directory_tree_benchmark() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE files (id INTEGER PRIMARY KEY, name TEXT, path TEXT, parent_id INTEGER, is_dir INTEGER)",
        ).unwrap();
        let tx = db.transaction().unwrap();
        for id in 1..=10_500 {
            let parent = if id <= 500 {
                None
            } else {
                Some((id - 501) / 20 + 1)
            };
            tx.execute(
                "INSERT INTO files VALUES (?1, ?2, ?3, ?4, 1)",
                params![
                    id,
                    format!("dir-{id:05}"),
                    format!("C:/benchmark/{id}"),
                    parent
                ],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let mut measurements = Vec::new();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let result = tree(&db).unwrap();
            measurements.push(start.elapsed().as_millis());
            assert_eq!(result.len(), 500);
            assert!(result.iter().all(|node| node.children.len() == 20));
        }
        println!("10500 目录（500 根目录 × 20 子目录），3 次耗时 ms: {measurements:?}");
    }
}
