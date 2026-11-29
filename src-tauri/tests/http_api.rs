//! 本地 HTTP API 契约集成测试（无需外部网络或 Gopeed 引擎）。

use std::path::PathBuf;
use std::sync::Arc;

use folder_drive_lib::backend::util::random_u64;
use folder_drive_lib::backend::{self, routes, AppState, StartOptions};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};

struct LocalApp {
    root: PathBuf,
    state: Arc<AppState>,
    base: String,
    http: Client,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for LocalApp {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl LocalApp {
    async fn start(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "folder-drive-http-test-{tag}-{}-{}",
            std::process::id(),
            random_u64()
        ));
        let options = StartOptions::new(root.join("data"), None, root.join("missing-gopeed.exe"));
        let state = backend::build_state(&options).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = routes::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            root,
            state,
            base,
            http: backend::http_client_builder().no_proxy().build().unwrap(),
            server,
        }
    }

    async fn json(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let res = req.send().await.unwrap();
        let status = res.status();
        let val = res.json().await.unwrap_or(Value::Null);
        (status, val)
    }
}

#[test]
fn backend_reports_the_port_selected_after_a_bind_conflict() {
    let root = std::env::temp_dir().join(format!("folder-drive-port-{}", random_u64()));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = occupied.local_addr().unwrap().port();
        let mut options = StartOptions::new(root.join("data"), None, root.join("missing.exe"));
        let (default_port, default_tries) = (options.base_port, options.port_tries);
        assert_eq!((default_port, default_tries), (17210, 20));
        options.base_port = port;

        let backend = backend::start(options).await.unwrap();
        assert!(backend.port > port);
        assert!(backend.port - port < default_tries);
        assert_eq!(
            std::fs::read_to_string(&backend.state.paths.port_file).unwrap(),
            backend.port.to_string()
        );
        let status = backend::http_client_builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://127.0.0.1:{}/api/health", backend.port))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::OK);
    });
    drop(runtime);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn health_settings_and_task_config_contracts() {
    let app = LocalApp::start("sys").await;
    let (status, health) = app.json(Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["ok"], true);
    assert_eq!(health["gopeed"], false);
    assert!(health["version"].as_str().is_some());

    let (status, settings) = app.json(Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["download"]["ucConnections"], 300);
    assert_eq!(settings["download"]["httpConnections"], 0);
    assert_eq!(settings["download"]["maxRunning"], 3);

    let (status, updated) = app
        .json(
            Method::PUT,
            "/api/tasks/config",
            Some(json!({ "ucConnections": 1200, "maxRunning": 5 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["ucConnections"], 1000);
    assert_eq!(updated["maxRunning"], 5);
}

#[tokio::test]
async fn files_crud_upload_search_tree_and_range_download() {
    let app = LocalApp::start("files").await;

    // 新建目录
    let (status, dir) = app
        .json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "videos", "parent": "root" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let dir_id = dir["id"].as_i64().unwrap();

    // multipart 上传到子目录
    let boundary = "----FolderDriveTestBoundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"parent\"\r\n\r\n{dir_id}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"sample.txt\"\r\n\
         Content-Type: text/plain\r\n\r\n0123456789abcdef\r\n--{boundary}--\r\n"
    );
    let upload_res = app
        .http
        .post(format!("{}/api/files", app.base))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(upload_res.status(), StatusCode::OK);
    let uploaded: Value = upload_res.json().await.unwrap();
    let file_id = uploaded[0]["id"].as_i64().unwrap();

    // 列目录、祖先链、目录树、搜索
    let (_, list) = app
        .json(Method::GET, &format!("/api/files?parent={dir_id}"), None)
        .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, ancestors) = app
        .json(
            Method::GET,
            &format!("/api/files/{file_id}/ancestors"),
            None,
        )
        .await;
    assert_eq!(ancestors.as_array().unwrap().len(), 2);
    let (_, tree) = app.json(Method::GET, "/api/tree", None).await;
    assert_eq!(tree[0]["name"], "videos");
    let (_, search) = app.json(Method::GET, "/api/search?q=sample", None).await;
    assert_eq!(search[0]["id"], file_id);

    // HEAD 与 Range 200 / 206 / 416 下载
    let head = app
        .http
        .head(format!("{}/api/files/{file_id}/download", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()["accept-ranges"], "bytes");
    assert_eq!(head.headers()["content-length"], "16");

    let partial = app
        .http
        .get(format!("{}/api/files/{file_id}/download", app.base))
        .header("Range", "bytes=4-7")
        .send()
        .await
        .unwrap();
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.headers()["content-range"], "bytes 4-7/16");
    assert_eq!(partial.text().await.unwrap(), "4567");

    let invalid = app
        .http
        .get(format!("{}/api/files/{file_id}/download", app.base))
        .header("Range", "bytes=99-120")
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // PATCH 改名与移动到 root
    let (status, patched) = app
        .json(
            Method::PATCH,
            &format!("/api/files/{file_id}"),
            Some(json!({ "name": "renamed.txt", "parent": "root" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["name"], "renamed.txt");
    assert_eq!(patched["parent_id"], Value::Null);
}

#[tokio::test]
async fn share_routes_keep_platform_specific_request_errors() {
    let app = LocalApp::start("share-errors").await;
    for (path, payload, status, message) in [
        (
            "/api/cloud/parse",
            json!({ "shareLink": " " }),
            StatusCode::BAD_REQUEST,
            "缺少分享链接",
        ),
        (
            "/api/cloud/download",
            json!({ "platform": "uc" }),
            StatusCode::BAD_REQUEST,
            "不支持的网盘类型",
        ),
        (
            "/api/cloud/redownload/999",
            Value::Null,
            StatusCode::NOT_FOUND,
            "任务不存在",
        ),
        (
            "/api/uc/parse",
            json!({}),
            StatusCode::BAD_REQUEST,
            "缺少分享链接",
        ),
        (
            "/api/uc/list-folder",
            json!({ "shareId": "abc", "session": {} }),
            StatusCode::BAD_REQUEST,
            "缺少目录参数",
        ),
        (
            "/api/uc/download",
            json!({ "shareId": "abc" }),
            StatusCode::BAD_REQUEST,
            "缺少下载参数",
        ),
    ] {
        let (actual, body) = app.json(Method::POST, path, Some(payload)).await;
        assert_eq!(actual, status, "{path}: {body}");
        assert_eq!(body["error"], message, "{path}");
    }
}

#[tokio::test]
async fn storage_migration_rolls_back_all_owners_on_setting_failure() {
    let app = LocalApp::start("migration-rollback").await;
    let old = app.state.storage.get();
    let (status, directory) = app
        .json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "keep-dir", "parent": "root" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = directory["id"].as_i64().unwrap();
    let task_dir = old.join("offline/task-1");
    std::fs::create_dir_all(&task_dir).unwrap();
    std::fs::write(task_dir.join("payload"), b"keep").unwrap();
    {
        let db = app.state.db.lock().unwrap();
        db.execute(
            "INSERT INTO tasks (id, status, target_dir, created_at, updated_at)
             VALUES (1, 'done', ?1, '', '')",
            [task_dir.to_str().unwrap()],
        )
        .unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_storage_setting BEFORE INSERT ON settings
             WHEN NEW.key = 'storage_dir' BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .unwrap();
    }

    let target = app.root.join("target");
    let (status, _) = app
        .json(
            Method::PUT,
            "/api/settings/storage-dir",
            Some(json!({ "dir": target, "moveFiles": true })),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(app.state.storage.get(), old);
    assert_eq!(std::fs::read(task_dir.join("payload")).unwrap(), b"keep");
    assert!(target.read_dir().unwrap().next().is_none());
    let db = app.state.db.lock().unwrap();
    let path: String = db
        .query_row("SELECT path FROM files WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(PathBuf::from(path), old.join("keep-dir"));
    let path: String = db
        .query_row("SELECT target_dir FROM tasks WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(PathBuf::from(path), task_dir);
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE key = 'storage_dir'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn storage_switch_update_gate_cookies_and_history() {
    let app = LocalApp::start("gate").await;

    // 占用 UpdateGate 写入锁时写接口应返回 503
    {
        let _lock = app.state.update_gate.begin_install().unwrap();
        let (status, body) = app
            .json(
                Method::POST,
                "/api/dirs",
                Some(json!({ "name": "blocked", "parent": "root" })),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body["error"].as_str().is_some());
    }

    // 新建一个文件再执行存储目录迁移
    let (status, _) = app
        .json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "keep-dir", "parent": "root" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let next_dir = app.root.join("migrated_storage");
    let (status, switched) = app
        .json(
            Method::PUT,
            "/api/settings/storage-dir",
            Some(json!({ "dir": next_dir.to_string_lossy(), "moveFiles": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switched["changed"], true);
    assert!(next_dir.join("keep-dir").is_dir());

    // UC Cookie 与历史接口
    assert_eq!(
        app.json(Method::PUT, "/api/cookie", Some(json!({ "cookie": "a=1" })))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        app.json(Method::GET, "/api/cookie", None).await.1["hasCookie"],
        true
    );
    assert_eq!(
        app.json(Method::DELETE, "/api/cookie", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        app.json(Method::GET, "/api/history", None).await.1,
        json!([])
    );
}
