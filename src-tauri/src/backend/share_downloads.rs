//! 分享解析、历史重下与创建下载任务的应用编排。

use std::time::Duration;

use serde_json::{json, Value};
use url::Url;

use super::cloud::{self, cookies, uc, DriveFile};
use super::db::lock_db;
use super::error::{ApiError, ApiResult};
use super::models::{ParentRef, TaskDto};
use super::settings;
use super::tasks::CreateTaskParams;
use super::util::{json_field_string, json_i64, json_text, sanitize_filename};
use super::AppState;

fn load_cloud_credential(state: &AppState, platform: &str) -> ApiResult<Value> {
    let db = lock_db(&state.db)?;
    settings::get_cloud_credential(&db, &state.paths.data_dir, platform)
}

pub(super) async fn parse_cloud_share(state: &AppState, link: &str) -> ApiResult<Value> {
    let (platform, _, _, _) = cloud::parse_link(link)?;
    let credential = load_cloud_credential(state, &platform)?;
    cloud::parse(&state.client, link, &credential).await
}

pub(super) async fn list_cloud_folder(state: &AppState, body: &mut Value) -> ApiResult<Value> {
    let platform = json_text(body, "platform");
    let share_id = json_text(body, "shareId");
    if share_id.is_empty() {
        return Err(ApiError::bad_request("缺少分享 ID"));
    }
    let parent = body["pdirFid"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let credential = load_cloud_credential(state, &platform)?;
    let session = body
        .get_mut("session")
        .filter(|v| v.is_object())
        .ok_or_else(|| ApiError::bad_request("缺少分享会话"))?;
    let files = cloud::list_folder(
        &state.client,
        &platform,
        &share_id,
        parent.as_deref(),
        session,
        &credential,
    )
    .await?;
    Ok(json!({ "files": files, "session": session }))
}

pub(super) async fn create_cloud_download(state: &AppState, body: &Value) -> ApiResult<TaskDto> {
    let platform = json_text(body, "platform");
    cloud::platform_name(&platform)?;
    let share_id = json_text(body, "shareId");
    let share_link = json_text(body, "shareLink");
    let (link_platform, link_id, _, _) = cloud::parse_link(&share_link)?;
    if platform != link_platform || share_id != link_id {
        return Err(ApiError::bad_request(
            "分享链接与网盘会话不一致，请重新解析",
        ));
    }
    let file: DriveFile = serde_json::from_value(body["file"].clone())
        .map_err(|_| ApiError::bad_request("缺少有效文件参数"))?;
    if file.fid.is_empty() || file.name.is_empty() {
        return Err(ApiError::bad_request("文件 ID 或名称为空"));
    }
    let filename = sanitize_filename(&file.name);
    if filename.is_empty() || filename == "." || filename == ".." {
        return Err(ApiError::bad_request("文件名无效"));
    }
    let destination_id = ParentRef::parse_json(body.get("destinationId")).as_option()?;
    state.tasks.validate_destination(destination_id)?;
    let credential = load_cloud_credential(state, &platform)?;
    let resolved = cloud::resolve(
        &state.client,
        &platform,
        &share_id,
        &body["session"],
        &file,
        &credential,
    )
    .await?;
    // 只记录重新解析需要的文件信息，不把 Cookie、Authorization 或校验令牌写入任务元数据。
    state
        .tasks
        .create(CreateTaskParams {
            source: platform,
            url: Some(resolved.url),
            torrent_id: None,
            torrent_name: None,
            filename: Some(filename.clone()),
            headers: Some(resolved.headers),
            uc: None,
            cloud: Some(json!({
                "shareId": share_id,
                "shareLink": share_link,
                "file": file,
                "filename": filename,
                "size": file.size,
                "parentId": file.parent_id,
                "passcode": json_text(&body["session"], "passcode")
            })),
            connections: None,
            destination_id,
        })
        .await
}

pub(super) async fn redownload_cloud_task(state: &AppState, id: i64) -> ApiResult<TaskDto> {
    let task = state
        .tasks
        .get(id)?
        .ok_or_else(|| ApiError::not_found("任务不存在"))?;
    cloud::platform_name(&task.source)?;
    let meta = &task.metadata["cloud"];
    let link = json_text(meta, "shareLink");
    let mut url = Url::parse(&link).map_err(|_| ApiError::bad_request("任务缺少原始分享链接"))?;
    let passcode = json_text(meta, "passcode");
    if !passcode.is_empty() {
        url.query_pairs_mut().clear().append_pair("pwd", &passcode);
    }
    let credential = load_cloud_credential(state, &task.source)?;
    let mut parsed = cloud::parse(&state.client, url.as_str(), &credential).await?;
    let parent = json_text(meta, "parentId");
    let file_id = json_text(&meta["file"], "fid");
    let file = if parent.is_empty() {
        parsed["files"]
            .as_array()
            .and_then(|a| a.iter().find(|f| json_text(f, "fid") == file_id))
            .cloned()
    } else {
        let files = cloud::list_folder(
            &state.client,
            &task.source,
            &json_text(&parsed, "shareId"),
            Some(&parent),
            &mut parsed["session"],
            &credential,
        )
        .await?;
        files
            .into_iter()
            .find(|f| f.fid == file_id)
            .map(|f| json!(f))
    }
    .ok_or_else(|| ApiError::not_found("分享中已找不到该文件"))?;
    parsed["file"] = file;
    parsed["destinationId"] = task.metadata["destinationId"].clone();
    create_cloud_download(state, &parsed).await
}

pub(super) async fn parse_uc_share(state: &AppState, body: &Value) -> ApiResult<Value> {
    let object = body.as_object();
    let Some(share_link) = object
        .and_then(|o| o.get("shareLink"))
        .and_then(Value::as_str)
    else {
        return Err(ApiError::bad_request("缺少分享链接"));
    };
    uc::validate_share_origin(share_link).map_err(ApiError::bad_request)?;
    let supplied = object
        .and_then(|o| o.get("cookie"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let saved = {
        let db = lock_db(&state.db)?;
        settings::get_uc_cookie(&db, &state.paths.data_dir)?
    };
    let cookie = if supplied.is_empty() {
        saved
    } else {
        supplied.to_string()
    };
    let parsed = uc::parse(&state.client, share_link, &cookie)
        .await
        .map_err(ApiError::internal)?;
    let mut value = serde_json::to_value(parsed).map_err(|e| ApiError::internal(e.to_string()))?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("cookieUsed".to_string(), json!(!cookie.is_empty()));
    }
    Ok(value)
}

pub(super) async fn list_uc_folder(state: &AppState, body: &Value) -> ApiResult<Value> {
    let object = body.as_object();
    let share_id = object
        .and_then(|o| o.get("shareId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let session = object
        .and_then(|o| o.get("session"))
        .and_then(Value::as_object);
    let stoken = session
        .and_then(|s| s.get("stoken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if share_id.is_empty() || stoken.is_empty() {
        return Err(ApiError::bad_request("缺少目录参数"));
    }
    let pdir = object
        .and_then(|o| o.get("pdirFid"))
        .and_then(Value::as_str);
    let ctoken = session
        .and_then(|s| s.get("ctoken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let cookies = session
        .and_then(|s| s.get("cookies"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let saved = {
        let db = lock_db(&state.db)?;
        settings::get_uc_cookie(&db, &state.paths.data_dir)?
    };
    let (cookies, ctoken) = cookies::merge_cookies_with_ctoken(cookies, &saved, ctoken);
    let files = uc::list_folder(&state.client, share_id, stoken, pdir, &ctoken, &cookies)
        .await
        .map_err(ApiError::internal)?;
    Ok(json!({ "files": files }))
}

pub(super) async fn create_uc_download(state: &AppState, body: &Value) -> ApiResult<TaskDto> {
    let destination_id = ParentRef::parse_json(body.get("destinationId")).as_option()?;
    state.tasks.validate_destination(destination_id)?;
    let object = body.as_object();
    let share_id = object
        .and_then(|o| o.get("shareId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let fid = object
        .and_then(|o| o.get("fid"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if share_id.is_empty() || fid.is_empty() {
        return Err(ApiError::bad_request("缺少下载参数"));
    }
    let stoken = object
        .and_then(|o| o.get("stoken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let share_fid_token = object
        .and_then(|o| o.get("shareFidToken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let ctoken = object
        .and_then(|o| o.get("ctoken"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let cookies = object
        .and_then(|o| o.get("cookies"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let saved = {
        let db = lock_db(&state.db)?;
        settings::get_uc_cookie(&db, &state.paths.data_dir)?
    };
    let (cookies, ctoken) = cookies::merge_cookies_with_ctoken(cookies, &saved, ctoken);
    let url = uc::get_download_url(
        &state.client,
        share_id,
        stoken,
        fid,
        share_fid_token,
        &ctoken,
        &cookies,
    )
    .await
    .map_err(ApiError::internal)?;
    let probe = uc::probe_download_url(&state.client, &url, &cookies, Duration::from_secs(8)).await;
    if probe.kind == "cookie_expired" {
        return Err(ApiError::with_kind(
            403,
            "UC Cookie 已失效，请在设置中更新后重试",
            "cookie_expired",
        ));
    }
    if probe.kind == "url_invalid" {
        return Err(ApiError::with_kind(
            502,
            "直链校验失败（签名无效），请重试",
            "url_invalid",
        ));
    }
    let headers = uc::download_headers(&cookies, &ctoken);
    let uc_meta = json!({
        "shareId": share_id,
        "stoken": stoken,
        "fid": fid,
        "shareFidToken": share_fid_token,
        "parentFid": object.and_then(|o| o.get("parentFid")).and_then(Value::as_str),
        "shareLink": object.and_then(|o| o.get("shareLink")).and_then(Value::as_str).unwrap_or(""),
        "filename": object.and_then(|o| o.get("filename")).and_then(Value::as_str).unwrap_or(""),
        "size": json_i64(object.and_then(|o| o.get("size"))).unwrap_or(0),
        "retryCount": 0,
        "lastRefreshAt": 0,
    });
    state
        .tasks
        .create(CreateTaskParams {
            source: "uc".to_string(),
            url: Some(url),
            torrent_id: None,
            torrent_name: None,
            filename: object
                .and_then(|o| o.get("filename"))
                .map(json_field_string),
            headers: Some(headers),
            uc: Some(uc_meta),
            cloud: None,
            connections: json_i64(object.and_then(|o| o.get("connections"))),
            destination_id,
        })
        .await
}
