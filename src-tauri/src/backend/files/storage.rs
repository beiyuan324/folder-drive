//! 存储目录切换与磁盘迁移编排。
//!
//! 迁移步骤：
//! 1. 获取 `UpdateGate` 独占许可并交给阻塞线程持有至结束；
//! 2. 确认无未完成下载任务，校验目标可写、目标为空且不与旧根互相包含；
//! 3. 按磁盘清单校验无符号链接/重解析点并复制（逐文件检查长度和 mtime）；
//! 4. 在单一 SQLite 事务内同步 `files`、`tasks` 与 `settings`，再切换内存 `Storage`；
//! 5. 失败回滚目标副本；成功后清理未变更的旧源文件并汇报未能清理的副本数量。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection};

use crate::backend::config::Storage;
use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::settings;
use crate::backend::util::{
    canonical_path, norm_path, now_ms, random_hex, relative_suffix, resolve_path,
};
use crate::backend::winutil::is_symlink_or_reparse;
use crate::backend::AppState;

use super::io_error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageSwitchResult {
    pub changed: bool,
    pub moved_files: i64,
    pub remaining_copies: usize,
}

/// 切换存储根目录入口（供 HTTP 路由薄调用）。
pub async fn switch_storage_dir(
    state: &Arc<AppState>,
    raw_dir: String,
    move_files: bool,
) -> ApiResult<StorageSwitchResult> {
    let guard = state
        .update_gate
        .begin_storage_change()
        .map_err(|error| ApiError::with_kind(503, error, "storage_busy"))?;
    let current = state.storage.get();
    let target = if raw_dir.is_empty() {
        state.default_storage.clone()
    } else {
        resolve_path(&raw_dir)
    };
    if norm_path(&target).eq_ignore_ascii_case(&norm_path(&current)) {
        return Ok(StorageSwitchResult {
            changed: false,
            moved_files: 0,
            remaining_copies: 0,
        });
    }

    let worker = state.clone();
    tokio::task::spawn_blocking(move || -> ApiResult<StorageSwitchResult> {
        let _guard = guard;
        if worker.tasks.unfinished_engine_task_count()? > 0 {
            return Err(ApiError::bad_request(
                "请先完成或删除未完成的下载任务，再切换存储目录",
            ));
        }
        std::fs::create_dir_all(&target).map_err(io_error)?;
        let current_real = canonical_path(&current).map_err(io_error)?;
        let target = canonical_path(&target).map_err(io_error)?;
        if current_real == target {
            return Ok(StorageSwitchResult {
                changed: false,
                moved_files: 0,
                remaining_copies: 0,
            });
        }
        if move_files
            && (relative_suffix(&norm_path(&current_real), &norm_path(&target)).is_some()
                || relative_suffix(&norm_path(&target), &norm_path(&current_real)).is_some())
        {
            return Err(ApiError::bad_request("新旧存储目录不能互相包含"));
        }
        let setting = if raw_dir.is_empty() {
            raw_dir
        } else {
            norm_path(&target)
        };
        let probe = target.join(format!(
            ".folder-drive-write-{}-{}",
            now_ms(),
            random_hex(8)
        ));
        let probe_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(io_error)?;
        drop(probe_file);
        std::fs::remove_file(&probe).map_err(io_error)?;

        let (moved_files, remaining_copies) = if move_files {
            move_storage_dir(&worker, &current, &target, &setting)?
        } else {
            switch_without_moving(&worker.db, &worker.storage, &target, &setting)?
        };
        Ok(StorageSwitchResult {
            changed: true,
            moved_files,
            remaining_copies,
        })
    })
    .await
    .map_err(|error| ApiError::internal(format!("存储目录切换失败: {error}")))?
}

fn switch_without_moving(
    db: &Mutex<Connection>,
    storage: &Storage,
    target: &Path,
    setting: &str,
) -> ApiResult<(i64, usize)> {
    std::fs::create_dir_all(target.join("offline")).map_err(io_error)?;
    let mut conn = lock_db(db)?;
    let tx = conn.transaction().map_err(ApiError::from_db)?;
    tx.execute("DELETE FROM files", [])
        .map_err(ApiError::from_db)?;
    settings::set_storage_dir_in_tx(&tx, setting)?;
    tx.commit().map_err(ApiError::from_db)?;
    storage.set(target.to_path_buf());
    Ok((0, 0))
}

/// 先按磁盘清单复制，再原子切换路径和设置；提交前失败时撤销本次复制。
/// 返回文件数及未能清理的旧副本数。耗时 I/O 不持有数据库锁。
pub fn move_storage_dir(
    state: &AppState,
    from: &Path,
    to: &Path,
    setting: &str,
) -> ApiResult<(i64, usize)> {
    let old_root = norm_path(from);
    let new_root = norm_path(to);
    if relative_suffix(&old_root, &new_root).is_some()
        || relative_suffix(&new_root, &old_root).is_some()
    {
        return Err(ApiError::bad_request("新旧存储目录不能相同或互相包含"));
    }

    if std::fs::read_dir(to).map_err(io_error)?.next().is_some() {
        return Err(ApiError::bad_request(
            "迁移目标必须为空目录，以免覆盖现有文件",
        ));
    }
    let mut directories = vec![PathBuf::new()];
    let mut sources = Vec::new();
    let mut index = 0;
    while index < directories.len() {
        let relative = directories[index].clone();
        for entry in std::fs::read_dir(from.join(&relative)).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let metadata = std::fs::symlink_metadata(entry.path()).map_err(io_error)?;
            if is_symlink_or_reparse(&metadata) {
                return Err(ApiError::bad_request(format!(
                    "存储目录包含链接或重解析点，请先移出后迁移: {}",
                    entry.path().display()
                )));
            }
            let child = relative.join(entry.file_name());
            let dest = to.join(&child);
            if metadata.is_dir() {
                if dest.exists() && !dest.is_dir() {
                    return Err(ApiError::bad_request(format!(
                        "目标路径冲突: {}",
                        dest.display()
                    )));
                }
                directories.push(child);
            } else {
                if dest.exists() {
                    return Err(ApiError::bad_request(format!(
                        "目标文件已存在: {}",
                        dest.display()
                    )));
                }
                sources.push(child);
            }
        }
        index += 1;
    }

    let mut created_files = Vec::new();
    let mut created_dirs = Vec::new();
    let mut snapshots = Vec::new();
    let copied = (|| -> ApiResult<()> {
        for relative in &directories {
            let dest = to.join(relative);
            if !dest.exists() {
                std::fs::create_dir(&dest).map_err(io_error)?;
                created_dirs.push(dest);
            }
        }
        for relative in &sources {
            let source = from.join(relative);
            let dest = to.join(relative);
            let mut input = std::fs::File::open(&source).map_err(io_error)?;
            let before = input.metadata().map_err(io_error)?;
            let modified = before.modified().map_err(io_error)?;
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .map_err(io_error)?;
            created_files.push(dest);
            let bytes = std::io::copy(&mut input, &mut output).map_err(io_error)?;
            output.sync_all().map_err(io_error)?;
            let after = input.metadata().map_err(io_error)?;
            if bytes != before.len()
                || after.len() != before.len()
                || after.modified().map_err(io_error)? != modified
            {
                return Err(ApiError::bad_request(format!(
                    "文件在迁移期间发生变化: {}",
                    source.display()
                )));
            }
            snapshots.push((source, before.len(), modified));
        }

        let mut conn = lock_db(&state.db)?;
        let tx = conn.transaction().map_err(ApiError::from_db)?;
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
            if let Some(relative) = relative_suffix(&old_root, &path) {
                tx.execute(
                    "UPDATE files SET path = ?1 WHERE id = ?2",
                    params![norm_path(&to.join(relative)), id],
                )
                .map_err(ApiError::from_db)?;
            }
        }
        state.tasks.migrate_task_paths_in_tx(&tx, &old_root, to)?;
        settings::set_storage_dir_in_tx(&tx, setting)?;
        tx.commit().map_err(ApiError::from_db)?;
        state.storage.set(to.to_path_buf());
        Ok(())
    })();

    if let Err(mut err) = copied {
        let mut remaining = 0;
        for path in created_files.iter().rev() {
            if std::fs::remove_file(path).is_err() {
                remaining += 1;
            }
        }
        for path in created_dirs.iter().rev() {
            if std::fs::remove_dir(path).is_err() {
                remaining += 1;
            }
        }
        if remaining > 0 {
            err.message.push_str(&format!(
                "；原目录保持不变，目标目录有 {remaining} 项副本未清理"
            ));
        }
        return Err(err);
    }

    // 提交后只删除清单中的源文件和空目录，保留迁移期间外部新增的内容。
    let mut remaining = 0;
    for (source, size, modified) in snapshots {
        let unchanged = std::fs::metadata(&source).is_ok_and(|meta| {
            meta.len() == size && meta.modified().is_ok_and(|time| time == modified)
        });
        if !unchanged || std::fs::remove_file(&source).is_err() {
            remaining += 1;
        }
    }
    for relative in directories.iter().rev() {
        let _ = std::fs::remove_dir(from.join(relative));
    }
    Ok((sources.len() as i64, remaining))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::files::{mkdir, register_upload};
    use crate::backend::models::ParentRef;
    use crate::backend::util::random_u64;
    use crate::backend::{build_state, StartOptions};

    fn test_state(tag: &str) -> (PathBuf, Arc<AppState>) {
        let root = std::env::temp_dir().join(format!(
            "folder-drive-storage-{tag}-{}-{}",
            std::process::id(),
            random_u64()
        ));
        let options = StartOptions::new(root.join("data"), None, root.join("missing-gopeed.exe"));
        let state = build_state(&options).unwrap();
        (root, state)
    }

    #[tokio::test]
    async fn switches_and_migrates_storage_dir_safely() {
        let (root, state) = test_state("migrate");
        let old_storage = state.storage.get();
        let tmp = state.paths.tmp_dir.join("up.txt");
        std::fs::write(&tmp, b"payload-123").unwrap();
        {
            let db = lock_db(&state.db).unwrap();
            let dir = mkdir(&db, &old_storage, "folder", &ParentRef::Root).unwrap();
            register_upload(&db, &old_storage, &ParentRef::Id(dir.id), &tmp, "up.txt").unwrap();
        }

        // 目标非空时拒绝迁移
        let non_empty = root.join("non_empty");
        std::fs::create_dir_all(&non_empty).unwrap();
        std::fs::write(non_empty.join("keep.txt"), b"x").unwrap();
        assert!(
            switch_storage_dir(&state, non_empty.to_string_lossy().to_string(), true)
                .await
                .is_err()
        );

        // 空目标迁移成功
        let target = root.join("next_storage");
        let res = switch_storage_dir(&state, target.to_string_lossy().to_string(), true)
            .await
            .unwrap();
        assert!(res.changed);
        assert_eq!(res.moved_files, 1);
        assert_eq!(res.remaining_copies, 0);
        assert!(target.join("folder").join("up.txt").exists());
        assert!(!old_storage.join("folder").join("up.txt").exists());

        // 不迁移模式切换清空缓存但保留旧文件
        let target2 = root.join("third_storage");
        let res2 = switch_storage_dir(&state, target2.to_string_lossy().to_string(), false)
            .await
            .unwrap();
        assert!(res2.changed);
        assert_eq!(res2.moved_files, 0);
        assert!(target.join("folder").join("up.txt").exists());

        let _ = std::fs::remove_dir_all(root);
    }
}
