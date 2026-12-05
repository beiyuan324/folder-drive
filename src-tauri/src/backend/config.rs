//! 路径与目录配置。
//!
//! - 数据目录：%APPDATA%/folder-drive（env FOLDER_DRIVE_DATA_DIR 可覆盖，测试/开发用）
//! - 存储根目录：默认 %APPDATA%/folder-drive/storage（env FOLDER_DRIVE_STORAGE_DIR 可覆盖），
//!   运行时可由设置接口切换（Arc<RwLock> 全局态）。
//! - 所有路径统一正斜杠存储（norm_path），FS 操作用原生 PathBuf。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub(super) const OFFLINE_DIR_NAME: &str = "offline";

pub(super) fn task_staging_dir(offline_dir: &Path, task_id: i64) -> PathBuf {
    offline_dir.join(format!("task-{task_id}"))
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub gopeed_dir: PathBuf,
    pub db_dir: PathBuf,
    pub db_file: PathBuf,
    pub port_file: PathBuf,
    pub secret_file: PathBuf,
    pub access_log_file: PathBuf,
    pub tmp_dir: PathBuf,
    pub tmp_torrents_dir: PathBuf,
    pub torrents_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: &Path) -> Self {
        let tmp_dir = data_dir.join("tmp");
        Paths {
            data_dir: data_dir.to_path_buf(),
            gopeed_dir: data_dir.join("gopeed"),
            db_dir: data_dir.join("data"),
            db_file: data_dir.join("data").join("folder-drive.db"),
            port_file: data_dir.join("server.port"),
            secret_file: data_dir.join(".secret"),
            access_log_file: data_dir.join("access.log"),
            tmp_torrents_dir: tmp_dir.join("torrents"),
            tmp_dir,
            torrents_dir: data_dir.join("torrents"),
        }
    }
}

/// 数据目录解析：env FOLDER_DRIVE_DATA_DIR > %APPDATA%/folder-drive > ~/.folder-drive
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("FOLDER_DRIVE_DATA_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("folder-drive");
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".folder-drive")
}

/// 后端端口文件：%APPDATA%/folder-drive/server.port
pub fn port_file_path() -> PathBuf {
    Paths::new(&resolve_data_dir()).port_file
}

/// 网盘存储目录 env 覆盖（测试/开发用），无则 None
pub fn storage_dir_override() -> Option<PathBuf> {
    std::env::var("FOLDER_DRIVE_STORAGE_DIR")
        .ok()
        .map(PathBuf::from)
}

/// 默认存储根目录（= storage_dir 覆盖值，否则 data_dir/storage）
pub fn default_storage_dir(data_dir: &Path, override_dir: Option<&Path>) -> PathBuf {
    match override_dir {
        Some(p) => p.to_path_buf(),
        None => data_dir.join("storage"),
    }
}

/// 存储根目录的运行时共享句柄。
#[derive(Clone)]
pub struct Storage {
    root: Arc<RwLock<PathBuf>>,
    // 删除目录跨越异步回收站操作，与下载文件登记互斥。
    pub(super) registration_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Storage {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            root: Arc::new(RwLock::new(dir)),
            registration_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn get(&self) -> PathBuf {
        self.root.read().unwrap().clone()
    }

    pub fn set(&self, dir: PathBuf) {
        *self.root.write().unwrap() = dir;
    }

    /// 离线下载暂存目录（storage/offline）
    pub fn offline_dir(&self) -> PathBuf {
        self.get().join(OFFLINE_DIR_NAME)
    }
}
