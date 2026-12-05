//! 访问日志缓冲：每 3 秒或累计 1024 条时批量写入应用数据目录的 access.log。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::util::now_iso;

const BATCH_SIZE: usize = 1024;

#[derive(Clone)]
pub struct AccessLog {
    path: PathBuf,
    buffer: Arc<Mutex<Vec<String>>>,
    writer: Arc<Mutex<()>>,
}

impl AccessLog {
    pub fn new(path: PathBuf) -> Self {
        AccessLog {
            path,
            buffer: Arc::new(Mutex::new(Vec::new())),
            writer: Arc::new(Mutex::new(())),
        }
    }

    pub fn push(&self, method: &str, url: &str) {
        let mut buffer = self.buffer.lock().unwrap();
        buffer.push(format!("{} {} {}\n", now_iso(), method, url));
        if buffer.len() >= BATCH_SIZE {
            drop(buffer);
            self.write_batch(BATCH_SIZE);
        }
    }

    pub fn spawn_flusher(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3));
            loop {
                interval.tick().await;
                this.flush();
            }
        });
    }

    pub fn flush(&self) {
        self.write_batch(1);
    }

    fn write_batch(&self, min_entries: usize) {
        let _writer = self.writer.lock().unwrap();
        let chunk = {
            let mut buffer = self.buffer.lock().unwrap();
            if buffer.len() < min_entries {
                return;
            }
            buffer.drain(..).collect::<String>()
        };
        if let Err(error) = append(&self.path, &chunk) {
            eprintln!("[folder-drive] 写入访问日志失败: {error}");
        }
    }
}

fn append(path: &Path, chunk: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(chunk.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::util::random_u64;

    #[test]
    fn capacity_and_explicit_flush_write_each_entry_once_in_order() {
        let path = std::env::temp_dir().join(format!("folder-drive-access-{}.log", random_u64()));
        let log = AccessLog::new(path.clone());
        for index in 0..BATCH_SIZE - 1 {
            log.push("GET", &format!("/{index}"));
        }
        assert!(!path.exists());
        log.clone().push("GET", &format!("/{}", BATCH_SIZE - 1));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().lines().count(),
            BATCH_SIZE
        );
        log.push("GET", &format!("/{BATCH_SIZE}"));
        log.flush();
        log.flush();
        let contents = std::fs::read_to_string(&path).unwrap();
        let urls: Vec<_> = contents
            .lines()
            .map(|line| line.rsplit(' ').next().unwrap())
            .collect();
        assert_eq!(
            urls,
            (0..=BATCH_SIZE)
                .map(|index| format!("/{index}"))
                .collect::<Vec<_>>()
        );
        std::fs::remove_file(path).unwrap();
    }
}
