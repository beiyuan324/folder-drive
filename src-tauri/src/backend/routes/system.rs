//! 系统健康检查、设置信息与存储目录切换路由。

use std::path::Path;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::error::ApiResult;
use crate::backend::storage_migration;
use crate::backend::AppState;

use super::BodyJson;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "gopeed": state.gopeed.ready(),
        "version": VERSION,
    }))
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn settings_payload(state: &AppState) -> ApiResult<Value> {
    let storage = state.storage.get();
    let config = state.tasks.get_config()?;
    Ok(json!({
        "storageDir": path_string(&storage),
        "defaultStorageDir": path_string(&state.default_storage),
        "dataDir": path_string(&state.paths.data_dir),
        "gopeedDir": path_string(&state.paths.gopeed_dir),
        "gopeed": {
            "running": state.gopeed.ready(),
            "port": state.gopeed.port(),
            "base": state.gopeed.base(),
        },
        "download": config,
    }))
}

pub async fn settings(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    Ok(Json(settings_payload(&state)?))
}

pub async fn set_storage_dir(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<Value>> {
    let object = body.as_object();
    let raw = object
        .and_then(|o| o.get("dir"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let move_files = object
        .and_then(|o| o.get("moveFiles"))
        .map(|v| v != &Value::Bool(false))
        .unwrap_or(true);

    let result = storage_migration::switch_storage_dir(&state, raw, move_files).await?;
    let mut payload = settings_payload(&state)?;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("changed".to_string(), json!(result.changed));
        if result.changed {
            obj.insert("movedFiles".to_string(), json!(result.moved_files));
            obj.insert(
                "remainingCopies".to_string(),
                json!(result.remaining_copies),
            );
        }
    }
    Ok(Json(payload))
}
