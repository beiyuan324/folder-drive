//! 本地 HTTP API 契约集成测试（无需外部网络或 Gopeed 引擎）。

use std::path::PathBuf;
use std::sync::Arc;

use folder_drive_lib::backend::util::random_u64;
use folder_drive_lib::backend::{self, routes, AppState, StartOptions};
use reqwest::{header, Client, Method, StatusCode};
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

#[test]
fn unusable_database_path_returns_a_startup_error() {
    let root = std::env::temp_dir().join(format!("folder-drive-db-error-{}", random_u64()));
    let options = StartOptions::new(root.join("data"), None, root.join("missing.exe"));
    let database = backend::config::Paths::new(&options.data_dir).db_file;
    std::fs::create_dir_all(&database).unwrap();
    let result = std::panic::catch_unwind(|| {
        let options = StartOptions::new(root.join("data"), None, root.join("missing.exe"));
        backend::build_state(&options)
    });
    assert!(result.is_ok(), "数据库错误不应引发 panic");
    assert!(result.unwrap().is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn occupied_http_port_does_not_start_download_engine() {
    use folder_drive_lib::backend::gopeed::GopeedSpawner;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingSpawner(Arc<AtomicUsize>);
    impl GopeedSpawner for CountingSpawner {
        fn spawn(
            &self,
            _host: &str,
            _port: u16,
            _token: &str,
            _storage_dir: &std::path::Path,
        ) -> std::io::Result<tokio::process::Child> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(std::io::Error::other("不应启动下载引擎"))
        }
    }

    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = std::env::temp_dir().join(format!("folder-drive-bind-test-{}", random_u64()));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut options = StartOptions::new(root.join("data"), None, root.join("missing.exe"));
    options.base_port = occupied.local_addr().unwrap().port();
    options.port_tries = 1;
    options.spawner = Some(Arc::new(CountingSpawner(calls.clone())));
    let result =
        tokio::time::timeout(std::time::Duration::from_secs(1), backend::start(options)).await;
    assert!(result.is_ok(), "端口占用时不应等待下载引擎启动");
    assert!(result.unwrap().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[cfg(windows)]
#[tokio::test]
async fn only_one_backend_can_open_the_same_data_directory() {
    let root = std::env::temp_dir().join(format!("folder-drive-single-instance-{}", random_u64()));
    let options = StartOptions::new(root.join("data"), None, root.join("missing.exe"));
    let first = backend::build_state(&options).unwrap();
    let second = backend::build_state(&options);
    let blocked = second.as_ref().err().map(|err| err.message.clone());
    drop(second);
    drop(first);
    let reopened = backend::build_state(&options);
    let reopened_ok = reopened.is_ok();
    drop(reopened);
    folder_drive_lib::backend::winutil::move_to_recycle_bin(&root)
        .await
        .unwrap();
    assert!(
        blocked.is_some_and(|error| error.contains("已有实例")),
        "第二个实例未被拒绝"
    );
    assert!(reopened_ok, "首个实例退出后应能重新打开数据目录");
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
async fn loopback_preflight_and_range_headers_keep_the_browser_contract() {
    let app = LocalApp::start("cors").await;
    let url = format!("{}/api/files", app.base);
    for origin in [
        "http://localhost:5173",
        "http://127.0.0.1:5173",
        "http://[::1]:5173",
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
    ] {
        let response = app
            .http
            .request(Method::OPTIONS, &url)
            .header(header::ORIGIN, origin)
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "Range")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let headers = response.headers();
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], origin);
        assert_eq!(headers[header::VARY], "Origin");
        assert_eq!(
            headers[header::ACCESS_CONTROL_ALLOW_METHODS],
            "GET,POST,PUT,PATCH,DELETE,OPTIONS"
        );
        assert_eq!(
            headers[header::ACCESS_CONTROL_ALLOW_HEADERS],
            "Content-Type,Range"
        );
        assert_eq!(
            headers[header::ACCESS_CONTROL_EXPOSE_HEADERS],
            "Content-Range,Content-Length,Accept-Ranges"
        );
    }

    for (host, origin, error) in [
        (
            "example.test",
            "http://localhost:5173",
            "本地接口仅接受回环地址",
        ),
        (
            "127.0.0.1",
            "http://example.test",
            "禁止外部网页访问本地网盘接口",
        ),
    ] {
        let response = app
            .http
            .request(Method::OPTIONS, &url)
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        assert_eq!(response.json::<Value>().await.unwrap()["error"], error);
    }
}

#[tokio::test]
async fn legacy_database_preserves_tasks_and_enables_wal_and_foreign_keys() {
    let app = LocalApp::start("legacy-db").await;
    let path = app.root.join("legacy.db");
    {
        let legacy = rusqlite::Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE tasks (id INTEGER PRIMARY KEY, source_url TEXT NOT NULL);
                 INSERT INTO tasks VALUES (42, 'https://example.test/file');",
            )
            .unwrap();
    }

    // 第二次打开验证迁移可重复执行，旧记录及新字段写入均可保留。
    for expected in ["", "{}"] {
        let db = backend::db::open_db(&path).unwrap();
        let journal_mode: String = db
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        let foreign_keys: i64 = db
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "wal");
        assert_eq!(foreign_keys, 1);
        let (url, metadata): (String, String) = db
            .query_row(
                "SELECT source_url, metadata FROM tasks WHERE id = 42",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(url, "https://example.test/file");
        assert_eq!(metadata, expected);
        db.execute("UPDATE tasks SET metadata = '{}' WHERE id = 42", [])
            .unwrap();
    }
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

#[tokio::test]
async fn credential_and_config_write_failures_are_reported_without_partial_changes() {
    let app = LocalApp::start("settings-write-failure").await;
    {
        let db = app.state.db.lock().unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_settings BEFORE INSERT ON settings
             WHEN NEW.key IN ('uc_cookie', 'cloud_quark', 'http_connections')
             BEGIN SELECT RAISE(ABORT, 'settings write failure'); END;",
        )
        .unwrap();
    }
    for (path, payload) in [
        ("/api/cookie", json!({ "cookie": "a=1" })),
        ("/api/cloud/credentials/quark", json!({ "cookie": "b=2" })),
        (
            "/api/tasks/config",
            json!({ "ucConnections": 20, "httpConnections": 30 }),
        ),
    ] {
        let (status, _) = app.json(Method::PUT, path, Some(payload)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}");
    }
    let db = app.state.db.lock().unwrap();
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn unreadable_secret_is_not_replaced_or_reported_as_saved() {
    let app = LocalApp::start("invalid-secret").await;
    let key = app.state.paths.secret_file.clone();
    std::fs::write(&key, b"damaged-key").unwrap();
    let (status, _) = app
        .json(Method::PUT, "/api/cookie", Some(json!({ "cookie": "a=1" })))
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(std::fs::read(key).unwrap(), b"damaged-key");
}

#[tokio::test]
async fn lost_credential_key_is_not_replaced_when_another_platform_is_saved() {
    let app = LocalApp::start("missing-secret").await;
    assert_eq!(
        app.json(Method::PUT, "/api/cookie", Some(json!({ "cookie": "a=1" })))
            .await
            .0,
        StatusCode::OK
    );
    let key = app.state.paths.secret_file.clone();
    std::fs::rename(&key, app.root.join("saved-secret")).unwrap();
    assert_eq!(
        app.json(Method::GET, "/api/cookie", None).await.0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        app.json(
            Method::PUT,
            "/api/cloud/credentials/quark",
            Some(json!({ "cookie": "b=2" }))
        )
        .await
        .0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(!key.exists());
}

#[tokio::test]
async fn moved_directory_is_not_recreated_when_opened_by_stale_id() {
    let app = LocalApp::start("moved-directory").await;
    let (_, directory) = app
        .json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "before", "parent": "root" })),
        )
        .await;
    let id = directory["id"].as_i64().unwrap();
    let before = app.state.storage.get().join("before");
    let after = app.state.storage.get().join("after");
    std::fs::rename(&before, &after).unwrap();
    let (status, _) = app
        .json(Method::GET, &format!("/api/files?parent={id}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!before.exists());
    assert!(after.is_dir());
}

#[tokio::test]
async fn failed_rename_rolls_back_filesystem_and_index() {
    let app = LocalApp::start("rename-failure").await;
    let (_, directory) = app
        .json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "before", "parent": "root" })),
        )
        .await;
    let id = directory["id"].as_i64().unwrap();
    let before = app.state.storage.get().join("before");
    let after = app.state.storage.get().join("after");
    std::fs::write(before.join("keep.txt"), b"keep").unwrap();
    {
        let db = app.state.db.lock().unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_rename BEFORE UPDATE ON files
             BEGIN SELECT RAISE(ABORT, 'rename failure'); END;",
        )
        .unwrap();
    }
    let (status, _) = app
        .json(
            Method::PATCH,
            &format!("/api/files/{id}"),
            Some(json!({ "name": "after" })),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(std::fs::read(before.join("keep.txt")).unwrap(), b"keep");
    assert!(!after.exists());
    let db = app.state.db.lock().unwrap();
    let stored: String = db
        .query_row("SELECT name FROM files WHERE id = ?1", [id], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, "before");
}

#[tokio::test]
async fn interrupted_upload_cleans_up_partial_temporary_file() {
    use tokio::io::AsyncWriteExt;
    let app = LocalApp::start("upload-disconnect").await;
    let address = app.base.strip_prefix("http://").unwrap();
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!(
        "POST /api/files HTTP/1.1\r\nHost: {address}\r\nContent-Type: multipart/form-data; boundary=boundary\r\nContent-Length: 100000\r\n\r\n--boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"partial.txt\"\r\n\r\npartial"
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_dir(&app.state.paths.tmp_dir)
                .unwrap()
                .next()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("未观察到上传暂存文件");
    drop(socket);
    let cleaned = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_dir(&app.state.paths.tmp_dir)
                .unwrap()
                .next()
                .is_none()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(cleaned.is_ok(), "上传中断后仍有部分暂存文件");
}

#[tokio::test]
async fn uc_cookie_is_not_sent_to_non_uc_share_host() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let leaked = Arc::new(AtomicBool::new(false));
    let capture = leaked.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let attacker = listener.local_addr().unwrap();
    let router = axum::Router::new().route(
        "/s/fake",
        axum::routing::get(move |headers: axum::http::HeaderMap| {
            let capture = capture.clone();
            async move {
                capture.store(
                    headers.contains_key(axum::http::header::COOKIE),
                    Ordering::SeqCst,
                );
                (
                    StatusCode::FOUND,
                    [(axum::http::header::LOCATION, "http://[invalid")],
                )
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let app = LocalApp::start("uc-cookie-host").await;
    assert_eq!(
        app.json(
            Method::PUT,
            "/api/cookie",
            Some(json!({ "cookie": "test-secret=1" }))
        )
        .await
        .0,
        StatusCode::OK
    );
    let link = format!("http://{attacker}/s/fake?next=https://drive.uc.cn/s/example");
    let (status, _) = app
        .json(
            Method::POST,
            "/api/uc/parse",
            Some(json!({ "shareLink": link })),
        )
        .await;
    server.abort();
    assert!(
        !leaked.load(Ordering::SeqCst),
        "UC Cookie 被发送到非官方主机"
    );
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn failed_task_path_update_does_not_leave_a_queued_task() {
    let app = LocalApp::start("task-path-failure").await;
    {
        let db = app.state.db.lock().unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_task_path BEFORE UPDATE ON tasks
             BEGIN SELECT RAISE(ABORT, 'task path failure'); END;",
        )
        .unwrap();
    }
    let (status, _) = app
        .json(
            Method::POST,
            "/api/tasks",
            Some(json!({ "source": "url", "url": "https://example.com/file" })),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, tasks) = app.json(Method::GET, "/api/tasks", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        tasks.as_array().unwrap().is_empty(),
        "失败的任务不应保持排队状态"
    );
}

#[tokio::test]
async fn multipart_registration_failure_restores_all_staged_files() {
    use folder_drive_lib::backend::files::register_completed_download;
    use folder_drive_lib::backend::util::norm_path;
    let root = std::env::temp_dir().join(format!("folder-drive-register-failure-{}", random_u64()));
    let storage = root.join("storage");
    let staging = storage.join("offline/task-9");
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("one.txt"), b"one").unwrap();
    std::fs::write(staging.join("two.txt"), b"two").unwrap();
    let mut db = folder_drive_lib::backend::db::open_db(&root.join("test.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_second_file BEFORE INSERT ON files
         WHEN NEW.name = 'two.txt'
         BEGIN SELECT RAISE(ABORT, 'file index failure'); END;",
    )
    .unwrap();
    let result = register_completed_download(
        &mut db,
        &storage,
        9,
        &norm_path(&staging),
        "download",
        None,
        |_, _| Ok(()),
    );
    let one = std::fs::read(staging.join("one.txt"));
    let two = std::fs::read(staging.join("two.txt"));
    drop(db);
    folder_drive_lib::backend::winutil::move_to_recycle_bin(&root)
        .await
        .unwrap();
    assert!(result.is_err());
    assert_eq!(one.unwrap(), b"one");
    assert_eq!(two.unwrap(), b"two");
}

#[test]
fn uc_share_validation_requires_official_https_host() {
    use folder_drive_lib::backend::cloud::uc::validate_share_origin;
    assert!(validate_share_origin("https://drive.uc.cn/s/abc").is_ok());
    assert!(validate_share_origin("https://fast.uc.cn/s/abc").is_ok());
    assert!(validate_share_origin("https://drive.uc.cn.evil.example/s/abc").is_err());
    assert!(
        validate_share_origin("https://evil.example/redirect?next=https://drive.uc.cn/").is_err()
    );
    assert!(validate_share_origin("http://drive.uc.cn/s/abc").is_err());
}

#[test]
fn uc_share_input_is_limited_to_official_share_hosts() {
    use folder_drive_lib::backend::cloud::uc::validate_share_origin;
    assert!(validate_share_origin("https://evil.uc.cn/s/abc").is_err());
    assert!(validate_share_origin("https://drive.uc.cn/s/abc").is_ok());
}

#[cfg(windows)]
#[tokio::test]
async fn junction_cannot_read_or_write_outside_storage() {
    let app = LocalApp::start("junction").await;
    let outside = app.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), b"outside").unwrap();
    let junction = app.state.storage.get().join("junction");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (dir_id, file_id) = {
        let db = app.state.db.lock().unwrap();
        db.execute(
            "INSERT INTO files (name, is_dir, path, size, mime, created_at, updated_at) VALUES ('junction', 1, ?1, 0, '', '', '')",
            [junction.to_string_lossy().replace('\\', "/")],
        ).unwrap();
        let dir_id = db.last_insert_rowid();
        db.execute(
            "INSERT INTO files (name, parent_id, is_dir, path, size, mime, created_at, updated_at) VALUES ('secret.txt', ?1, 0, ?2, 7, 'text/plain', '', '')",
            rusqlite::params![dir_id, junction.join("secret.txt").to_string_lossy().replace('\\', "/")],
        ).unwrap();
        (dir_id, db.last_insert_rowid())
    };
    let response = app
        .http
        .get(format!("{}/api/files/{file_id}/download", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        app.json(Method::GET, &format!("/api/files?parent={dir_id}"), None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.json(
            Method::POST,
            "/api/dirs",
            Some(json!({ "name": "new", "parent": dir_id }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.json(
            Method::PATCH,
            &format!("/api/files/{file_id}"),
            Some(json!({ "name": "renamed" }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert!(!outside.join("new").exists());
    assert_eq!(
        std::fs::read(outside.join("secret.txt")).unwrap(),
        b"outside"
    );
}

#[tokio::test]
async fn completed_registration_recovers_after_interrupted_commit() {
    use folder_drive_lib::backend::files::{register_completed_download, search};
    use folder_drive_lib::backend::util::norm_path;
    let child_root = std::env::var_os("FOLDER_DRIVE_TEST_INTERRUPTED_REGISTRATION");
    if let Some(child_root) = child_root {
        let root = PathBuf::from(child_root);
        let storage = root.join("storage");
        let staging = storage.join("offline/task-9");
        let mut db = folder_drive_lib::backend::db::open_db(&root.join("test.db")).unwrap();
        let _ = register_completed_download(
            &mut db,
            &storage,
            9,
            &norm_path(&staging),
            "bundle",
            None,
            |_, _| {
                std::process::exit(73);
            },
        );
        panic!("应在提交前终止子进程");
    }
    for single in [true, false] {
        let root = std::env::temp_dir().join(format!(
            "folder-drive-interrupted-registration-{}",
            random_u64()
        ));
        let storage = root.join("storage");
        let staging = storage.join("offline/task-9");
        std::fs::create_dir_all(staging.join("nested")).unwrap();
        std::fs::write(staging.join("one.txt"), b"one").unwrap();
        if !single {
            std::fs::write(staging.join("nested/two.txt"), b"two").unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "completed_registration_recovers_after_interrupted_commit",
                "--nocapture",
            ])
            .env("FOLDER_DRIVE_TEST_INTERRUPTED_REGISTRATION", &root)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let mut db = folder_drive_lib::backend::db::open_db(&root.join("test.db")).unwrap();
        register_completed_download(
            &mut db,
            &storage,
            9,
            &norm_path(&staging),
            "bundle",
            None,
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(search(&db, "one.txt", 10).unwrap().len(), 1);
        let one = if single {
            storage.join("one.txt")
        } else {
            storage.join("bundle/one.txt")
        };
        assert_eq!(std::fs::read(one).unwrap(), b"one");
        if !single {
            assert_eq!(search(&db, "two.txt", 10).unwrap().len(), 1);
            assert_eq!(
                std::fs::read(storage.join("bundle/nested/two.txt")).unwrap(),
                b"two"
            );
        }
        drop(db);
        folder_drive_lib::backend::winutil::move_to_recycle_bin(&root)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn interrupted_registration_rejects_an_external_recovery_path() {
    use folder_drive_lib::backend::files::register_completed_download;
    use folder_drive_lib::backend::util::norm_path;
    let root = std::env::temp_dir().join(format!(
        "folder-drive-invalid-registration-{}",
        random_u64()
    ));
    let storage = root.join("storage");
    let staging = storage.join("offline/task-9");
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("data.txt"), b"original").unwrap();
    std::fs::write(root.join("outside.txt"), b"outside").unwrap();
    std::fs::write(
        storage.join("offline/.task-9.registration"),
        r#"[{"source":"data.txt","destination":"../outside.txt"}]"#,
    )
    .unwrap();
    let mut db = folder_drive_lib::backend::db::open_db(&root.join("test.db")).unwrap();
    let error = register_completed_download(
        &mut db,
        &storage,
        9,
        &norm_path(&staging),
        "bundle",
        None,
        |_, _| Ok(()),
    )
    .unwrap_err();
    assert!(error.message.contains("非法路径"));
    assert_eq!(std::fs::read(root.join("outside.txt")).unwrap(), b"outside");
    assert_eq!(
        std::fs::read(staging.join("data.txt")).unwrap(),
        b"original"
    );
    drop(db);
    folder_drive_lib::backend::winutil::move_to_recycle_bin(&root)
        .await
        .unwrap();
}
