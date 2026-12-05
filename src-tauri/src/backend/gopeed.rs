//! gopeed-web 进程管理器。
//! Rust 后端负责进程托管与 REST 客户端；gopeed 本身仍作为唯一下载引擎保留。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::broadcast;

use super::http_client::direct_client;
use super::util::{encode_uri_component, random_hex};
use super::winutil::{terminate_pid, CREATE_NO_WINDOW};

const HOST: &str = "127.0.0.1";
const MAX_RESTARTS: u32 = 5;

#[derive(Debug, Clone)]
pub enum GopeedEvent {
    Started,
    Exited { code: Option<i32> },
}

/// 可注入的进程启动器：生产环境使用 RealGopeedSpawner，测试可提供 mock。
pub trait GopeedSpawner: Send + Sync + 'static {
    fn spawn(
        &self,
        host: &str,
        port: u16,
        token: &str,
        storage_dir: &Path,
    ) -> std::io::Result<Child>;
}

#[derive(Debug, Clone)]
pub struct RealGopeedSpawner {
    pub exe_path: PathBuf,
}

impl GopeedSpawner for RealGopeedSpawner {
    fn spawn(
        &self,
        host: &str,
        port: u16,
        token: &str,
        storage_dir: &Path,
    ) -> std::io::Result<Child> {
        let mut command = Command::new(&self.exe_path);
        command
            .args([
                "-A",
                host,
                "-P",
                &port.to_string(),
                "-T",
                token,
                "-d",
                &storage_dir.to_string_lossy(),
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn()
    }
}

#[derive(Debug)]
pub(crate) enum GopeedRequestError {
    Rejected(String),
    Uncertain(String),
}

impl std::fmt::Display for GopeedRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(message) | Self::Uncertain(message) => f.write_str(message),
        }
    }
}

struct ManagerInner {
    #[cfg(windows)]
    job: Option<super::winutil::ChildJob>,
    generation: String,
    pid: Option<u32>,
    port: Option<u16>,
    base: Option<String>,
    stopping: bool,
    restarts: u32,
}

/// gopeed 进程 + REST 客户端。所有状态通过 Mutex 保护，异步请求不会持锁。
pub struct GopeedManager {
    exe_path: PathBuf,
    storage_dir: PathBuf,
    token: String,
    spawner: Arc<dyn GopeedSpawner>,
    client: reqwest::Client,
    inner: Mutex<ManagerInner>,
    events: broadcast::Sender<GopeedEvent>,
    pid_sink: Option<Arc<Mutex<Option<u32>>>>,
}

impl std::fmt::Debug for GopeedManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GopeedManager")
            .field("exe_path", &self.exe_path)
            .field("storage_dir", &self.storage_dir)
            .field("token", &"<redacted>")
            .field("port", &self.port())
            .field("base", &self.base())
            .finish()
    }
}

impl GopeedManager {
    pub fn new(
        exe_path: PathBuf,
        storage_dir: PathBuf,
        pid_sink: Option<Arc<Mutex<Option<u32>>>>,
    ) -> Arc<Self> {
        Self::with_spawner(
            exe_path.clone(),
            storage_dir,
            Arc::new(RealGopeedSpawner { exe_path }),
            pid_sink,
        )
    }

    pub fn with_spawner(
        exe_path: PathBuf,
        storage_dir: PathBuf,
        spawner: Arc<dyn GopeedSpawner>,
        pid_sink: Option<Arc<Mutex<Option<u32>>>>,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(32);
        let token = random_hex(16);
        Arc::new(GopeedManager {
            exe_path,
            storage_dir,
            token,
            spawner,
            // 本地回环必须直连：reqwest 默认启用 system-proxy，会读取 Windows 系统代理
            // （如 Clash 127.0.0.1:7897），把对 gopeed 的 127.0.0.1 请求转发给代理导致 502/超时。
            client: direct_client(),
            inner: Mutex::new(ManagerInner {
                #[cfg(windows)]
                job: None,
                generation: random_hex(16),
                pid: None,
                port: None,
                base: None,
                stopping: false,
                restarts: 0,
            }),
            events,
            pid_sink,
        })
    }

    pub fn token(&self) -> String {
        self.token.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<GopeedEvent> {
        self.events.subscribe()
    }

    pub fn running(&self) -> bool {
        self.inner.lock().unwrap().pid.is_some()
    }

    pub fn ready(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.pid.is_some() && inner.base.is_some()
    }

    pub fn pid(&self) -> Option<u32> {
        self.inner.lock().unwrap().pid
    }

    pub(crate) fn generation(&self) -> String {
        self.inner.lock().unwrap().generation.clone()
    }

    pub fn port(&self) -> Option<u16> {
        self.inner.lock().unwrap().port
    }

    pub fn base(&self) -> Option<String> {
        self.inner.lock().unwrap().base.clone()
    }

    #[cfg(test)]
    pub(crate) fn set_test_base(&self, base: String) {
        self.inner.lock().unwrap().base = Some(base);
    }

    /// 启动 gopeed 并等待 REST 健康检查。
    pub async fn start(self: &Arc<Self>) -> Result<(), String> {
        let already_running = {
            let mut inner = self.inner.lock().unwrap();
            inner.stopping = false;
            let running = inner.pid.is_some();
            if !running {
                inner.restarts = 0;
            }
            running
        };
        if already_running {
            return self.wait_ready(Duration::from_secs(30)).await;
        }
        let port = free_port().map_err(|e| e.to_string())?;
        // 缺少可执行文件时记录并触发重试；上层通常会在启动前检查 exists。
        let _ = self.spawn_process(port);
        self.wait_ready(Duration::from_secs(30)).await?;
        let _ = self.events.send(GopeedEvent::Started);
        Ok(())
    }

    fn spawn_process(self: &Arc<Self>, port: u16) -> Result<(), String> {
        // 与安装停止共用互斥区，禁止已排队的自动重启跨过停止检查。
        let mut inner = self.inner.lock().unwrap();
        if inner.stopping {
            return Err("gopeed 正在停止".to_string());
        }
        if inner.pid.is_some() {
            return Ok(());
        }
        inner.port = Some(port);
        inner.base = Some(format!("http://{HOST}:{port}"));
        let spawned = (|| -> std::io::Result<Child> {
            #[cfg(windows)]
            let job = super::winutil::ChildJob::new()?;
            let mut child = self
                .spawner
                .spawn(HOST, port, &self.token, &self.storage_dir)?;
            #[cfg(windows)]
            {
                let result = child
                    .id()
                    .ok_or_else(|| std::io::Error::other("下载引擎没有进程 ID"))
                    .and_then(|pid| job.assign(pid));
                if let Err(error) = result {
                    let _ = child.start_kill();
                    return Err(std::io::Error::other(format!("无法托管下载引擎: {error}")));
                }
                inner.job = Some(job);
            }
            Ok(child)
        })();
        let child = match spawned {
            Ok(child) => child,
            Err(err) => {
                drop(inner);
                eprintln!("[gopeed] 启动失败: {err}");
                self.mark_exited(None);
                self.schedule_restart();
                return Err(err.to_string());
            }
        };
        let pid = child.id();
        inner.generation = random_hex(16);
        inner.pid = pid;
        if let Some(sink) = &self.pid_sink {
            *sink.lock().unwrap() = pid;
        }
        drop(inner);

        let mut child = child;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Some(stdout) = stdout {
            let mut lines = BufReader::new(stdout).lines();
            tokio::spawn(async move {
                while let Ok(Some(line)) = lines.next_line().await {
                    if !line.trim().is_empty() {
                        eprintln!("[gopeed] {}", line.trim());
                    }
                }
            });
        }
        if let Some(stderr) = stderr {
            let mut lines = BufReader::new(stderr).lines();
            tokio::spawn(async move {
                while let Ok(Some(line)) = lines.next_line().await {
                    if !line.trim().is_empty() {
                        eprintln!("[gopeed:err] {}", line.trim());
                    }
                }
            });
        }

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let status = child.wait().await.ok();
            if let Some(manager) = weak.upgrade() {
                manager
                    .child_exited(pid, status.and_then(|s| s.code()))
                    .await;
            }
        });
        Ok(())
    }

    fn clear_runtime_state(&self, expected_pid: Option<u32>) -> Option<bool> {
        let mut inner = self.inner.lock().unwrap();
        if inner.pid != expected_pid {
            return None;
        }
        let should_restart = !inner.stopping && inner.restarts < MAX_RESTARTS;
        inner.pid = None;
        inner.base = None;
        #[cfg(windows)]
        {
            inner.job = None;
        }
        if let Some(sink) = &self.pid_sink {
            *sink.lock().unwrap() = None;
        }
        Some(should_restart)
    }

    fn mark_exited(&self, code: Option<i32>) {
        if self.clear_runtime_state(None).is_some() {
            let _ = self.events.send(GopeedEvent::Exited { code });
        }
    }

    async fn child_exited(self: Arc<Self>, pid: Option<u32>, code: Option<i32>) {
        let Some(should_restart) = self.clear_runtime_state(pid) else {
            return;
        };
        let _ = self.events.send(GopeedEvent::Exited { code });
        if should_restart {
            self.schedule_restart();
        } else if !self.inner.lock().unwrap().stopping {
            eprintln!("[gopeed] 重启次数超限，放弃");
        }
    }

    fn schedule_restart(self: &Arc<Self>) {
        let should_schedule = {
            let mut inner = self.inner.lock().unwrap();
            if inner.stopping || inner.restarts >= MAX_RESTARTS {
                false
            } else {
                inner.restarts += 1;
                eprintln!(
                    "[gopeed] 异常退出，1.5s 后重启 ({}/{})",
                    inner.restarts, MAX_RESTARTS
                );
                true
            }
        };
        if !should_schedule {
            return;
        }
        let weak: Weak<Self> = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(manager) = weak.upgrade() else {
                return;
            };
            if manager.inner.lock().unwrap().stopping {
                return;
            }
            let Ok(port) = free_port() else { return };
            if manager.spawn_process(port).is_ok() {
                if manager.wait_ready(Duration::from_secs(30)).await.is_ok() {
                    let _ = manager.events.send(GopeedEvent::Started);
                } else {
                    eprintln!("[gopeed] 重启后健康检查失败");
                }
            }
        });
    }

    /// 重启：换新端口、重新拉起、等待健康。
    pub async fn restart(self: &Arc<Self>) -> Result<(), String> {
        let port = free_port().map_err(|e| e.to_string())?;
        self.spawn_process(port)?;
        self.wait_ready(Duration::from_secs(30)).await?;
        let _ = self.events.send(GopeedEvent::Started);
        Ok(())
    }

    pub async fn wait_ready(&self, timeout: Duration) -> Result<(), String> {
        tokio::time::timeout(timeout, async {
            loop {
                if !self.running() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
                if self.info().await.is_ok() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        })
        .await
        .map_err(|_| "gopeed 启动超时".to_string())
    }

    /// 停止 gopeed；Tauri 退出路径也会直接按 pid 终止，避免等待 WebView 清理。
    pub async fn stop(&self) {
        let pid = {
            let mut inner = self.inner.lock().unwrap();
            inner.stopping = true;
            inner.pid
        };
        if let Some(pid) = pid {
            terminate_pid(pid);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.clear_runtime_state(pid);
    }

    /// 安装更新必须等到子进程 wait 确认退出，不能只清空本地 pid。
    pub async fn stop_for_update(&self) -> Result<(), String> {
        let pid = {
            let mut inner = self.inner.lock().unwrap();
            inner.stopping = true;
            inner.pid
        };
        if let Some(pid) = pid {
            terminate_pid(pid);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while self.running() {
            if tokio::time::Instant::now() >= deadline {
                return Err("下载引擎尚未退出，请稍后重试安装".to_string());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    /// updater 在启动安装器前直接退出主进程；额外保证停止标记不会恢复。
    pub fn before_update_exit(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.stopping = true;
        if let Some(pid) = inner.pid {
            terminate_pid(pid);
        }
    }

    // ---------- REST 客户端 ----------

    async fn req_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        self.req_json_with_outcome(method, path, body, None)
            .await
            .map_err(|error| error.to_string())
    }

    async fn req_json_with_outcome(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        generation: Option<&str>,
    ) -> Result<Value, GopeedRequestError> {
        let base = {
            let inner = self.inner.lock().unwrap();
            if generation.is_some_and(|expected| expected != inner.generation.as_str()) {
                return Err(GopeedRequestError::Rejected(
                    "下载引擎已重新启动，请重试".to_string(),
                ));
            }
            inner
                .base
                .clone()
                .ok_or_else(|| GopeedRequestError::Rejected("gopeed 未就绪".to_string()))?
        };
        let mut request = self
            .client
            .request(method, format!("{base}{path}"))
            .timeout(Duration::from_secs(30))
            .header("X-Api-Token", &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_connect() || error.is_builder() {
                GopeedRequestError::Rejected(error.to_string())
            } else {
                GopeedRequestError::Uncertain(error.to_string())
            }
        })?;
        let value: Value = response
            .json()
            .await
            .map_err(|_| GopeedRequestError::Uncertain("bad response".to_string()))?;
        let code = value
            .get("code")
            .and_then(Value::as_i64)
            .ok_or_else(|| GopeedRequestError::Uncertain("bad response".to_string()))?;
        if code != 0 {
            return Err(GopeedRequestError::Rejected(
                value
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("gopeed 请求失败")
                    .to_string(),
            ));
        }
        Ok(value.get("data").cloned().unwrap_or(Value::Null))
    }

    pub async fn info(&self) -> Result<Value, String> {
        self.req_json(Method::GET, "/api/v1/info", None).await
    }

    pub async fn get_config(&self) -> Result<Value, String> {
        self.req_json(Method::GET, "/api/v1/config", None).await
    }

    pub async fn put_config(&self, config: Value) -> Result<Value, String> {
        self.req_json(Method::PUT, "/api/v1/config", Some(config))
            .await
    }

    pub(crate) async fn create_task(
        &self,
        req: Value,
        opts: Value,
        generation: &str,
    ) -> Result<String, GopeedRequestError> {
        let data = self
            .req_json_with_outcome(
                Method::POST,
                "/api/v1/tasks",
                Some(json!({ "req": req, "opts": opts })),
                Some(generation),
            )
            .await?;
        match data {
            Value::String(id) if !id.is_empty() => Ok(id),
            _ => Err(GopeedRequestError::Uncertain(
                "下载引擎未返回任务 ID".to_string(),
            )),
        }
    }

    pub async fn list_tasks(&self) -> Result<Vec<Value>, String> {
        let data = self.req_json(Method::GET, "/api/v1/tasks", None).await?;
        data.as_array()
            .cloned()
            .ok_or_else(|| "下载引擎任务列表格式错误".to_string())
    }

    pub async fn get_task(&self, id: &str) -> Result<Value, String> {
        self.req_json(
            Method::GET,
            &format!("/api/v1/tasks/{}", encode_uri_component(id)),
            None,
        )
        .await
    }

    pub async fn pause(&self, id: &str) -> Result<Value, String> {
        self.req_json(
            Method::PUT,
            &format!("/api/v1/tasks/{}/pause", encode_uri_component(id)),
            None,
        )
        .await
    }

    pub async fn resume(&self, id: &str) -> Result<Value, String> {
        self.req_json(
            Method::PUT,
            &format!("/api/v1/tasks/{}/continue", encode_uri_component(id)),
            None,
        )
        .await
    }

    pub async fn remove(&self, id: &str, force: bool) -> Result<Value, String> {
        self.req_json(
            Method::DELETE,
            &format!("/api/v1/tasks/{}?force={force}", encode_uri_component(id)),
            None,
        )
        .await
    }

    pub fn map_status(status: &str) -> &'static str {
        match status {
            "ready" | "running" => "running",
            "pause" => "paused",
            "wait" => "queued",
            "error" => "error",
            "done" => "done",
            _ => "queued",
        }
    }
}

/// 申请一个临时本地端口。调用者随后立即启动服务。
fn free_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind((HOST, 0))?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests {
    use super::{direct_client, GopeedManager};
    use std::time::Duration;

    #[test]
    fn maps_gopeed_statuses_consistently() {
        assert_eq!(GopeedManager::map_status("ready"), "running");
        assert_eq!(GopeedManager::map_status("running"), "running");
        assert_eq!(GopeedManager::map_status("pause"), "paused");
        assert_eq!(GopeedManager::map_status("wait"), "queued");
        assert_eq!(GopeedManager::map_status("error"), "error");
        assert_eq!(GopeedManager::map_status("done"), "done");
        assert_eq!(GopeedManager::map_status("unknown"), "queued");
    }

    #[tokio::test]
    async fn stale_exit_does_not_clear_replacement_engine() {
        use std::sync::{Arc, Mutex};
        let sink = Arc::new(Mutex::new(Some(222)));
        let manager = GopeedManager::new(
            "unused.exe".into(),
            std::env::temp_dir(),
            Some(sink.clone()),
        );
        {
            let mut inner = manager.inner.lock().unwrap();
            inner.pid = Some(222);
            inner.base = Some("http://127.0.0.1:12345".into());
        }
        manager.clone().child_exited(Some(111), Some(1)).await;
        assert_eq!(manager.pid(), Some(222));
        assert_eq!(manager.base().as_deref(), Some("http://127.0.0.1:12345"));
        assert_eq!(*sink.lock().unwrap(), Some(222));
    }

    #[tokio::test]
    async fn readiness_deadline_includes_unresponsive_http_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let manager = GopeedManager::new("unused.exe".into(), std::env::temp_dir(), None);
        {
            let mut inner = manager.inner.lock().unwrap();
            inner.pid = Some(std::process::id());
            inner.base = Some(format!("http://{address}"));
        }
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            manager.wait_ready(Duration::from_millis(200)),
        )
        .await;
        server.abort();
        assert!(result.expect("健康检查请求超出了整体超时").is_err());
    }

    #[tokio::test]
    async fn saved_configuration_reports_engine_rejection() {
        use crate::backend::{
            config::Storage, settings::DownloadConfigPatch, tasks::TaskService,
            update_gate::UpdateGate,
        };
        use serde_json::json;
        use std::sync::{Arc, Mutex};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new().route(
            "/api/v1/config",
            axum::routing::get(|| async {
                axum::Json(json!({ "code": 1, "msg": "拒绝配置" }))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let manager = GopeedManager::new("unused.exe".into(), std::env::temp_dir(), None);
        {
            let mut inner = manager.inner.lock().unwrap();
            inner.pid = Some(std::process::id());
            inner.base = Some(format!("http://{address}"));
        }
        let db = crate::backend::db::open_db(std::path::Path::new(":memory:")).unwrap();
        let service = TaskService::new(
            Arc::new(Mutex::new(db)),
            Storage::new(std::env::temp_dir()),
            std::env::temp_dir(),
            manager,
            direct_client(),
            Duration::from_secs(2),
            UpdateGate::default(),
        );
        let result = service
            .set_config(DownloadConfigPatch {
                max_running: Some(json!(7)),
                ..Default::default()
            })
            .await;
        server.abort();
        let error = result.unwrap_err();
        assert!(error.message.contains("已保存"));
        assert_eq!(service.get_config().unwrap().max_running, 7);
    }

    #[tokio::test]
    async fn deleting_a_task_waits_until_engine_creation_finishes() {
        use crate::backend::{
            config::Storage,
            db::open_db,
            tasks::{CreateTaskParams, TaskService},
            update_gate::UpdateGate,
        };
        use serde_json::json;
        use std::sync::{Arc, Mutex};
        use tokio::sync::Notify;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let create_entered = entered.clone();
        let create_release = release.clone();
        let router = axum::Router::new()
            .route(
                "/api/v1/tasks",
                axum::routing::post(move || {
                    let entered = create_entered.clone();
                    let release = create_release.clone();
                    async move {
                        entered.notify_one();
                        release.notified().await;
                        axum::Json(json!({ "code": 0, "data": "gid-1" }))
                    }
                }),
            )
            .route(
                "/api/v1/tasks/{id}",
                axum::routing::delete(|| async { axum::Json(json!({ "code": 0, "data": null })) }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let root = std::env::temp_dir().join(format!(
            "folder-drive-create-race-{}-{}",
            std::process::id(),
            crate::backend::util::random_u64()
        ));
        let storage = root.join("storage");
        std::fs::create_dir_all(&storage).unwrap();
        let db = open_db(&root.join("test.db")).unwrap();
        let manager = GopeedManager::new("unused.exe".into(), root.clone(), None);
        {
            let mut inner = manager.inner.lock().unwrap();
            inner.pid = Some(std::process::id());
            inner.base = Some(format!("http://{address}"));
        }
        let service = TaskService::new(
            Arc::new(Mutex::new(db)),
            Storage::new(storage),
            root.clone(),
            manager,
            direct_client(),
            Duration::from_secs(2),
            UpdateGate::default(),
        );
        let creator = service.clone();
        let creation = tokio::spawn(async move {
            creator
                .create(CreateTaskParams {
                    source: "url".into(),
                    url: Some("https://example.com/file".into()),
                    torrent_id: None,
                    torrent_name: None,
                    filename: None,
                    headers: None,
                    uc: None,
                    cloud: None,
                    connections: None,
                    destination_id: None,
                })
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .unwrap();
        let id = service.list().unwrap()[0].id;
        let remover = service.clone();
        let deletion = tokio::spawn(async move { remover.remove(id, false).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waited_for_creation = !deletion.is_finished();
        release.notify_one();
        let created = creation.await.unwrap();
        let deleted = deletion.await.unwrap();
        server.abort();
        drop(service);
        crate::backend::winutil::move_to_recycle_bin(&root)
            .await
            .unwrap();
        assert!(waited_for_creation, "创建尚未完成时任务已被删除");
        assert!(created.is_ok());
        assert!(deleted.is_ok());
    }

    #[tokio::test]
    async fn engine_creation_error_preserves_existing_staging_data() {
        use crate::backend::{
            config::Storage,
            db::open_db,
            tasks::{CreateTaskParams, TaskService},
            update_gate::UpdateGate,
        };
        use serde_json::{json, Value};
        use std::sync::{Arc, Mutex};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new().route(
            "/api/v1/tasks",
            axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
                let path = std::path::Path::new(body["opts"]["path"].as_str().unwrap());
                std::fs::write(path.join("partial"), b"partial-data").unwrap();
                axum::Json(json!({ "code": 1, "msg": "连接中断" }))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let root = std::env::temp_dir().join(format!(
            "folder-drive-create-failure-{}-{}",
            std::process::id(),
            crate::backend::util::random_u64()
        ));
        let storage = root.join("storage");
        std::fs::create_dir_all(&storage).unwrap();
        let db = open_db(&root.join("test.db")).unwrap();
        let manager = GopeedManager::new("unused.exe".into(), root.clone(), None);
        {
            let mut inner = manager.inner.lock().unwrap();
            inner.pid = Some(std::process::id());
            inner.base = Some(format!("http://{address}"));
        }
        let service = TaskService::new(
            Arc::new(Mutex::new(db)),
            Storage::new(storage),
            root.clone(),
            manager,
            direct_client(),
            Duration::from_secs(2),
            UpdateGate::default(),
        );
        let created = service
            .create(CreateTaskParams {
                source: "url".into(),
                url: Some("https://example.com/file".into()),
                torrent_id: None,
                torrent_name: None,
                filename: None,
                headers: None,
                uc: None,
                cloud: None,
                connections: None,
                destination_id: None,
            })
            .await;
        let task = service.list().unwrap().remove(0);
        let partial = std::fs::read(std::path::Path::new(&task.target_dir).join("partial"));
        server.abort();
        drop(service);
        crate::backend::winutil::move_to_recycle_bin(&root)
            .await
            .unwrap();
        assert!(created.is_err());
        assert_eq!(task.status, "error");
        assert_eq!(partial.unwrap(), b"partial-data");
    }
}
