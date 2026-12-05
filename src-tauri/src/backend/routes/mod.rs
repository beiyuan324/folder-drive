//! Axum HTTP API 路由装配与中间件（CORS / 回环校验 / UpdateGate / 访问日志）。

mod files;
mod shares;
mod system;
mod tasks;

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::backend::AppState;

/// 宽松 JSON body 提取器：没有 body 时给 Null，字段访问行为与现有 API 对齐。
pub struct BodyJson(pub Value);

impl<S> FromRequest<S> for BodyJson
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state).await.unwrap_or_default();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        Ok(BodyJson(value))
    }
}

/// 构建完整 API Router。
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(system::health))
        .route("/api/settings", get(system::settings))
        .route("/api/settings/storage-dir", put(system::set_storage_dir))
        .route(
            "/api/files",
            get(files::list_files).post(files::upload_files),
        )
        .route(
            "/api/files/{id}",
            get(files::get_file)
                .patch(files::patch_file)
                .delete(files::delete_file),
        )
        .route("/api/files/{id}/ancestors", get(files::file_ancestors))
        .route(
            "/api/files/{id}/download",
            get(files::download_file).head(files::download_file),
        )
        .route("/api/tree", get(files::tree))
        .route("/api/search", get(files::search))
        .route("/api/dirs", post(files::make_dir))
        .route("/api/tmp-files", post(files::upload_tmp))
        .route(
            "/api/tasks",
            get(tasks::list_tasks).post(tasks::create_task),
        )
        .route(
            "/api/tasks/config",
            get(tasks::task_config).put(tasks::update_task_config),
        )
        .route("/api/tasks/{id}", get(tasks::get_task))
        .route("/api/tasks/{id}/pause", post(tasks::pause_task))
        .route("/api/tasks/{id}/resume", post(tasks::resume_task))
        .route("/api/tasks/{id}/delete", post(tasks::delete_task))
        .route("/api/cloud/parse", post(shares::cloud_parse))
        .route("/api/cloud/list-folder", post(shares::cloud_list_folder))
        .route("/api/cloud/download", post(shares::cloud_download))
        .route("/api/cloud/redownload/{id}", post(shares::cloud_redownload))
        .route(
            "/api/cloud/credentials/{platform}",
            get(shares::cloud_credential_status)
                .put(shares::save_cloud_credential)
                .delete(shares::clear_cloud_credential),
        )
        .route("/api/uc/parse", post(shares::uc_parse))
        .route("/api/uc/list-folder", post(shares::uc_list_folder))
        .route("/api/uc/download", post(shares::uc_download))
        .route(
            "/api/cookie",
            get(shares::cookie_status)
                .put(shares::save_cookie)
                .delete(shares::clear_cookie),
        )
        .route(
            "/api/history",
            get(tasks::history).delete(tasks::clear_history),
        )
        // axum 默认 body limit 是 2MB；multipart 需要支持单文件 4GB。
        .layer(DefaultBodyLimit::max(4usize * 1024 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            access_log_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            update_gate_middleware,
        ))
        .layer(middleware::from_fn(cors_middleware))
        .with_state(state)
}

async fn update_gate_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    // 切换存储目录由处理器取得独占许可，并将许可交给阻塞任务持有。
    if path == "/api/settings/storage-dir" && req.method() == Method::PUT {
        return next.run(req).await;
    }
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        && !matches!(path, "/api/files" | "/api/tree")
    {
        return next.run(req).await;
    }
    // 在读取请求体前持有许可，覆盖整个上传、任务创建和数据迁移过程。
    let _guard = match state.update_gate.enter() {
        Ok(guard) => guard,
        Err(error) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": error })),
            )
                .into_response()
        }
    };
    next.run(req).await
}

fn allowed_origin(origin: &str) -> bool {
    if matches!(
        origin,
        "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost"
    ) {
        return true;
    }
    url::Url::parse(origin).is_ok_and(|url| {
        url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

async fn cors_middleware(req: Request, next: Next) -> Response {
    if let Some(host) = req.headers().get(header::HOST) {
        let local = host
            .to_str()
            .ok()
            .and_then(|host| url::Url::parse(&format!("http://{host}")).ok())
            .is_some_and(|url| {
                matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                    && url.username().is_empty()
                    && url.password().is_none()
            });
        if !local {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "本地接口仅接受回环地址" })),
            )
                .into_response();
        }
    }
    let origin = req.headers().get(header::ORIGIN).cloned();
    if let Some(origin) = &origin {
        if !origin.to_str().is_ok_and(allowed_origin) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "禁止外部网页访问本地网盘接口" })),
            )
                .into_response();
        }
    }
    let mut response = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    if let Some(origin) = origin {
        add_cors_headers(response.headers_mut(), origin);
    }
    response
}

fn add_cors_headers(headers: &mut HeaderMap, origin: HeaderValue) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET,POST,PUT,PATCH,DELETE,OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type,Range"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Range,Content-Length,Accept-Ranges"),
    );
}

async fn access_log_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let url = req
        .uri()
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or(req.uri().path());
    state.access_log.push(req.method().as_str(), url);
    next.run(req).await
}
