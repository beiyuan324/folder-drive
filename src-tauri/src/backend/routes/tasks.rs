//! 任务与历史记录路由。

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::models::{ParentRef, TaskDto};
use crate::backend::settings::DownloadConfigPatch;
use crate::backend::tasks::CreateTaskParams;
use crate::backend::util::{json_field_string, json_i64};
use crate::backend::AppState;

use super::BodyJson;

pub async fn list_tasks(State(state): State<Arc<AppState>>) -> ApiResult<Json<Vec<TaskDto>>> {
    Ok(Json(state.tasks.list()?))
}

pub async fn create_task(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<(StatusCode, Json<TaskDto>)> {
    let object = body.as_object();
    let source = object
        .and_then(|o| o.get("source"))
        .and_then(Value::as_str)
        .unwrap_or("url")
        .to_string();
    let params = CreateTaskParams {
        source,
        url: object.and_then(|o| o.get("url")).map(json_field_string),
        torrent_id: json_i64(object.and_then(|o| o.get("torrentId"))),
        torrent_name: object
            .and_then(|o| o.get("torrentName"))
            .map(json_field_string),
        filename: object
            .and_then(|o| o.get("filename"))
            .map(json_field_string),
        headers: object.and_then(|o| o.get("headers")).cloned(),
        uc: object.and_then(|o| o.get("uc")).cloned(),
        cloud: object.and_then(|o| o.get("cloud")).cloned(),
        connections: json_i64(object.and_then(|o| o.get("connections"))),
        destination_id: ParentRef::parse_json(body.get("destinationId")).as_option()?,
    };
    let task = state.tasks.create(params).await?;
    Ok((StatusCode::CREATED, Json(task)))
}

pub async fn task_config(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(state.tasks.get_config()?)))
}

pub async fn update_task_config(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let object = body.as_object();
    if object.map(|o| o.is_empty()).unwrap_or(true) {
        return Err(ApiError::bad_request("没有可更新的参数"));
    }
    let result = state
        .tasks
        .set_config(DownloadConfigPatch {
            uc_connections: object.and_then(|o| o.get("ucConnections")).cloned(),
            http_connections: object.and_then(|o| o.get("httpConnections")).cloned(),
            max_running: object.and_then(|o| o.get("maxRunning")).cloned(),
        })
        .await?;
    Ok(Json(json!(result)))
}

pub async fn get_task(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<TaskDto>> {
    state
        .tasks
        .get(id)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("任务不存在"))
}

pub async fn pause_task(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<TaskDto>> {
    Ok(Json(state.tasks.pause(id).await?))
}

pub async fn resume_task(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<TaskDto>> {
    Ok(Json(state.tasks.resume(id).await?))
}

pub async fn delete_task(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let force = body
        .as_object()
        .and_then(|o| o.get("force"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    state.tasks.remove(id, force).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn history(State(state): State<Arc<AppState>>) -> ApiResult<Json<Vec<TaskDto>>> {
    Ok(Json(state.tasks.history()?))
}

pub async fn clear_history(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "deleted": state.tasks.clear_history()? })))
}
