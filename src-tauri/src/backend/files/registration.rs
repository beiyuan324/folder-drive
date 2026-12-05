//! 下载完成登记及崩溃恢复。登记和任务状态通过同一事务提交。

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::backend::config::{task_staging_dir, OFFLINE_DIR_NAME};
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::util::{
    assert_inside, canonical_path, mime_of, move_path, norm_path, now_iso, random_u64,
    relative_suffix, replace_windows_reserved_chars, unique_path, walk_files,
};

use super::io_error;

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
                    .eq_ignore_ascii_case(OFFLINE_DIR_NAME)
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
    let offline = storage.join(OFFLINE_DIR_NAME);
    let expected = task_staging_dir(&offline, task_id);
    if !norm_path(&target).eq_ignore_ascii_case(&norm_path(&expected)) {
        return Err(ApiError::bad_request("任务暂存路径不匹配，拒绝登记文件"));
    }
    assert_inside(storage, &target)?;
    let actual_storage = canonical_path(storage).map_err(io_error)?;
    let actual_offline = canonical_path(&offline).map_err(io_error)?;
    let actual_target = canonical_path(&target).map_err(io_error)?;
    if actual_offline.parent() != Some(actual_storage.as_path())
        || actual_target.parent() != Some(actual_offline.as_path())
        || actual_target.file_name() != target.file_name()
    {
        return Err(ApiError::bad_request("非法任务暂存路径"));
    }
    let journal = offline.join(format!(".task-{task_id}.registration"));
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
