//! 官方网盘分享解析、凭据配置与 UC 路由薄层。

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::models::TaskDto;
use crate::backend::settings;
use crate::backend::share_downloads;
use crate::backend::AppState;

use super::BodyJson;

pub async fn cloud_credential_status(
    State(state): State<Arc<AppState>>,
    AxumPath(platform): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let db = lock_db(&state.db)?;
    let configured = settings::cloud_credential_configured(&db, &state.paths.data_dir, &platform)?;
    Ok(Json(json!({ "configured": configured })))
}

pub async fn save_cloud_credential(
    State(state): State<Arc<AppState>>,
    AxumPath(platform): AxumPath<String>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let db = lock_db(&state.db)?;
    settings::save_cloud_credential(&db, &state.paths.data_dir, &platform, &body)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn clear_cloud_credential(
    State(state): State<Arc<AppState>>,
    AxumPath(platform): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let db = lock_db(&state.db)?;
    settings::clear_cloud_credential(&db, &platform)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn cloud_parse(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let link = body["shareLink"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少分享链接"))?;
    Ok(Json(
        share_downloads::parse_cloud_share(&state, link).await?,
    ))
}

pub async fn cloud_list_folder(
    State(state): State<Arc<AppState>>,
    BodyJson(mut body): BodyJson,
) -> ApiResult<Json<Value>> {
    Ok(Json(
        share_downloads::list_cloud_folder(&state, &mut body).await?,
    ))
}

pub async fn cloud_download(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<(StatusCode, Json<TaskDto>)> {
    Ok((
        StatusCode::CREATED,
        Json(share_downloads::create_cloud_download(&state, &body).await?),
    ))
}

pub async fn cloud_redownload(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<(StatusCode, Json<TaskDto>)> {
    Ok((
        StatusCode::CREATED,
        Json(share_downloads::redownload_cloud_task(&state, id).await?),
    ))
}

pub async fn uc_parse(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    Ok(Json(share_downloads::parse_uc_share(&state, &body).await?))
}

pub async fn uc_list_folder(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    Ok(Json(share_downloads::list_uc_folder(&state, &body).await?))
}

pub async fn uc_download(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<(StatusCode, Json<TaskDto>)> {
    Ok((
        StatusCode::CREATED,
        Json(share_downloads::create_uc_download(&state, &body).await?),
    ))
}

pub async fn cookie_status(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let db = lock_db(&state.db)?;
    Ok(Json(
        json!({ "hasCookie": settings::has_uc_cookie(&db, &state.paths.data_dir)? }),
    ))
}

pub async fn save_cookie(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let cookie = body
        .as_object()
        .and_then(|o| o.get("cookie"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if cookie.trim().is_empty() {
        return Err(ApiError::bad_request("Cookie 不能为空"));
    }
    let db = lock_db(&state.db)?;
    settings::save_uc_cookie(&db, &state.paths.data_dir, cookie)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn clear_cookie(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let db = lock_db(&state.db)?;
    settings::clear_uc_cookie(&db)?;
    Ok(Json(json!({ "ok": true })))
}
