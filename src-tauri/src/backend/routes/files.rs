//! 文件管理与流式/Range 下载路由。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use crate::backend::config::Paths;
use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::files::{self, RenamePatch};
use crate::backend::models::{FileDto, ParentRef, TreeNode};
use crate::backend::util::{
    assert_inside, basename_of, encode_uri_component, is_previewable, json_field_string, mime_of,
    now_ms, random_hex,
};
use crate::backend::AppState;

use super::BodyJson;

const MAX_UPLOAD_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024;

pub async fn list_files(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<Vec<FileDto>>> {
    let parent = ParentRef::parse_str(query.get("parent").map(String::as_str));
    let guard = state
        .update_gate
        .enter()
        .map_err(|error| ApiError::with_kind(503, error, "storage_busy"))?;
    let items = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let storage = state.storage.get();
        files::list_dir(&state.db, &storage, &parent)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取目录失败: {error}")))??;
    Ok(Json(items))
}

pub async fn get_file(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<FileDto>> {
    let db = lock_db(&state.db)?;
    files::get_row(&db, id)
        .map(|row| Json(row.dto()))
        .ok_or_else(|| ApiError::not_found("文件不存在"))
}

pub async fn file_ancestors(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<Vec<FileDto>>> {
    let db = lock_db(&state.db)?;
    match files::ancestors(&db, id)? {
        Some(chain) => Ok(Json(chain)),
        None => Err(ApiError::not_found("文件不存在")),
    }
}

pub async fn search(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<Vec<FileDto>>> {
    let q = query
        .get("q")
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_string();
    if q.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let db = lock_db(&state.db)?;
    Ok(Json(files::search(&db, &q, 50)?))
}

pub async fn tree(State(state): State<Arc<AppState>>) -> ApiResult<Json<Vec<TreeNode>>> {
    let db = lock_db(&state.db)?;
    Ok(Json(files::tree(&db)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedRange {
    None,
    Invalid,
    Partial { start: u64, end: u64 },
}

pub fn parse_range(value: Option<&HeaderValue>, size: u64) -> ParsedRange {
    let Some(value) = value.and_then(|v| v.to_str().ok()) else {
        return ParsedRange::None;
    };
    let Some(raw) = value.trim().strip_prefix("bytes=") else {
        return ParsedRange::None;
    };
    let Some((start_raw, end_raw)) = raw.split_once('-') else {
        return ParsedRange::None;
    };
    if start_raw.is_empty() && end_raw.is_empty() {
        return ParsedRange::None;
    }
    let (start, end) = if start_raw.is_empty() {
        let Some(suffix) = end_raw.parse::<u64>().ok() else {
            return ParsedRange::None;
        };
        (size.saturating_sub(suffix), size.saturating_sub(1))
    } else {
        let Some(start) = start_raw.parse::<u64>().ok() else {
            return ParsedRange::None;
        };
        let end = if end_raw.is_empty() {
            size.saturating_sub(1)
        } else {
            match end_raw.parse::<u64>() {
                Ok(value) => value.min(size.saturating_sub(1)),
                Err(_) => return ParsedRange::None,
            }
        };
        (start, end)
    };
    if start > end || start >= size {
        ParsedRange::Invalid
    } else {
        ParsedRange::Partial { start, end }
    }
}

pub async fn download_file(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let row = {
        let db = lock_db(&state.db)?;
        files::get_row(&db, id).ok_or_else(|| ApiError::not_found("文件不存在"))?
    };
    if row.is_dir {
        return Err(ApiError::bad_request("目录不可下载"));
    }
    let path = PathBuf::from(&row.path);
    assert_inside(&state.storage.get(), &path)?;
    if !path.exists() {
        return Err(ApiError::not_found("文件在磁盘上不存在"));
    }
    let stat = tokio::fs::metadata(&path)
        .await
        .map_err(|e| ApiError::from_io(&e))?;
    let size = stat.len();
    let preview =
        query.get("preview").map(|v| v == "1").unwrap_or(false) || is_previewable(&row.mime);
    let disposition = if preview { "inline" } else { "attachment" };
    let name = path
        .file_name()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_else(|| basename_of(&row.path));
    let encoded = encode_uri_component(&name);
    let range = parse_range(headers.get(header::RANGE), size);
    if matches!(range, ParsedRange::Invalid) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
        response.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes */{size}")).unwrap(),
        );
        return Ok(response);
    }

    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(if row.mime.is_empty() {
            mime_of(&name)
        } else {
            &row.mime
        })
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("{disposition}; filename*=UTF-8''{encoded}"))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );

    let (status, content_length, start) = match range {
        ParsedRange::Partial { start, end } => {
            response_headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).unwrap(),
            );
            (StatusCode::PARTIAL_CONTENT, end - start + 1, start)
        }
        ParsedRange::None => (StatusCode::OK, size, 0),
        ParsedRange::Invalid => unreachable!(),
    };
    response_headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&content_length.to_string()).unwrap(),
    );

    if method == Method::HEAD {
        return Ok((status, response_headers, Body::empty()).into_response());
    }

    let mut file = tokio::fs::File::open(&path)
        .await
        .map_err(|e| ApiError::from_io(&e))?;
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::from_io(&e))?;
    }
    let stream = ReaderStream::new(file.take(content_length));
    Ok((status, response_headers, Body::from_stream(stream)).into_response())
}

pub async fn make_dir(
    State(state): State<Arc<AppState>>,
    BodyJson(body): BodyJson,
) -> ApiResult<(StatusCode, Json<FileDto>)> {
    let object = body.as_object();
    let Some(name) = object.and_then(|o| o.get("name")).map(json_field_string) else {
        return Err(ApiError::bad_request("缺少目录名"));
    };
    let parent = ParentRef::parse_json(object.and_then(|o| o.get("parent")));
    let storage = state.storage.get();
    let db = lock_db(&state.db)?;
    let dto = files::mkdir(&db, &storage, &name, &parent)?;
    Ok((StatusCode::CREATED, Json(dto)))
}

pub async fn patch_file(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
    BodyJson(body): BodyJson,
) -> ApiResult<Json<FileDto>> {
    let object = body.as_object().cloned().unwrap_or_default();
    if !object.contains_key("name") && !object.contains_key("parent") {
        return Err(ApiError::bad_request("没有可更新的字段"));
    }
    let name = object.get("name").map(json_field_string);
    let parent = if object.contains_key("parent") {
        match ParentRef::parse_json(object.get("parent")) {
            ParentRef::Root => Some(None),
            ParentRef::Id(id) => Some(Some(id)),
            ParentRef::Invalid => return Err(ApiError::not_found("目录不存在")),
        }
    } else {
        None
    };
    let storage = state.storage.get();
    let mut db = lock_db(&state.db)?;
    Ok(Json(files::rename(
        &mut db,
        &storage,
        id,
        RenamePatch { name, parent },
    )?))
}

pub async fn delete_file(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<i64>,
) -> ApiResult<Json<Value>> {
    let storage = state.storage.get();
    let _guard = state.storage.registration_lock.lock().await;
    files::remove(&state.db, &storage, id).await?;
    Ok(Json(json!({ "ok": true })))
}

struct TempCleanup(Vec<PathBuf>);
impl Drop for TempCleanup {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub async fn upload_files(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> ApiResult<Json<Vec<FileDto>>> {
    let mut parent_raw: Option<String> = None;
    let mut files_to_register: Vec<(PathBuf, String)> = Vec::new();
    let mut cleanup = TempCleanup(Vec::new());
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::internal(format!("上传失败: {e}")))?
    {
        let name = field.name().map(str::to_string);
        match name.as_deref() {
            Some("parent") => {
                parent_raw = Some(
                    field
                        .text()
                        .await
                        .map_err(|e| ApiError::internal(format!("上传失败: {e}")))?,
                );
            }
            Some("files") => {
                let original = field
                    .file_name()
                    .map(str::to_string)
                    .unwrap_or_else(|| "upload".to_string());
                let tmp =
                    save_multipart_field(&mut field, &state.paths.data_dir, &original).await?;
                cleanup.0.push(tmp.clone());
                files_to_register.push((tmp, original));
                if files_to_register.len() > 100 {
                    return Err(ApiError::internal("Unexpected field"));
                }
            }
            _ => {}
        }
    }
    if files_to_register.is_empty() {
        return Err(ApiError::bad_request("未收到文件"));
    }
    let parent = ParentRef::parse_str(parent_raw.as_deref());
    let storage = state.storage.get();
    let db = lock_db(&state.db)?;
    let mut result = Vec::new();
    for (tmp, original) in files_to_register {
        result.push(files::register_upload(
            &db, &storage, &parent, &tmp, &original,
        )?);
    }
    cleanup.0.clear();
    Ok(Json(result))
}

pub async fn upload_tmp(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let mut saved: Option<(PathBuf, String)> = None;
    let mut cleanup = TempCleanup(Vec::new());
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::internal(format!("上传失败: {e}")))?
    {
        if field.name() == Some("file") && saved.is_none() {
            let original = field
                .file_name()
                .map(str::to_string)
                .unwrap_or_else(|| "upload".to_string());
            let tmp = save_multipart_field(&mut field, &state.paths.data_dir, &original).await?;
            cleanup.0.push(tmp.clone());
            saved = Some((tmp, original));
        }
    }
    let Some((tmp, original)) = saved else {
        return Err(ApiError::bad_request("未收到文件"));
    };
    if !original.to_lowercase().ends_with(".torrent") {
        return Err(ApiError::bad_request("仅支持 .torrent 文件"));
    }
    let dir = &state.paths.tmp_torrents_dir;
    std::fs::create_dir_all(dir).map_err(|e| ApiError::from_io(&e))?;
    let file_name = tmp
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{}-{}.torrent", now_ms(), random_hex(8)));
    let dest = dir.join(file_name);
    std::fs::rename(&tmp, &dest).map_err(|e| ApiError::from_io(&e))?;
    cleanup.0.clear();
    let name = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok((StatusCode::CREATED, Json(json!({ "name": name }))))
}

async fn save_multipart_field(
    field: &mut axum::extract::multipart::Field<'_>,
    data_dir: &Path,
    original: &str,
) -> ApiResult<PathBuf> {
    let dir = Paths::new(data_dir).tmp_dir;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::from_io(&e))?;
    let path = dir.join(format!(
        "{}-{}-{}",
        now_ms(),
        random_hex(8),
        basename_of(original)
    ));
    let mut cleanup = TempCleanup(vec![path.clone()]);
    let mut file = tokio::fs::File::create(&path)
        .await
        .map_err(|e| ApiError::from_io(&e))?;
    let mut total = 0u64;
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| ApiError::internal(format!("上传失败: {e}")))?
    {
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_UPLOAD_FILE_SIZE {
            return Err(ApiError::too_large("文件过大"));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| ApiError::from_io(&e))?;
    }
    file.flush().await.map_err(|e| ApiError::from_io(&e))?;
    drop(file);
    cleanup.0.clear();
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{parse_range, ParsedRange};
    use axum::http::HeaderValue;

    #[test]
    fn parses_http_byte_ranges_correctly() {
        assert_eq!(parse_range(None, 100), ParsedRange::None);
        assert_eq!(
            parse_range(Some(&HeaderValue::from_static("bytes=0-9")), 100),
            ParsedRange::Partial { start: 0, end: 9 }
        );
        assert_eq!(
            parse_range(Some(&HeaderValue::from_static("bytes=50-")), 100),
            ParsedRange::Partial { start: 50, end: 99 }
        );
        assert_eq!(
            parse_range(Some(&HeaderValue::from_static("bytes=-20")), 100),
            ParsedRange::Partial { start: 80, end: 99 }
        );
        assert_eq!(
            parse_range(Some(&HeaderValue::from_static("bytes=100-120")), 100),
            ParsedRange::Invalid
        );
        assert_eq!(
            parse_range(Some(&HeaderValue::from_static("bytes=50-10")), 100),
            ParsedRange::Invalid
        );
    }
}
