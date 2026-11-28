//! 四家官方网盘（UC、夸克、百度、迅雷）统一入口与编排模块；文件传输统一交给 Gopeed。

pub mod baidu;
pub mod cookies;
pub mod http;
pub mod quark;
pub mod uc;
pub mod xunlei;

use std::collections::HashSet;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::backend::db::lock_db;
use crate::backend::error::{ApiError, ApiResult};
use crate::backend::models::TaskDto;
use crate::backend::settings;
use crate::backend::tasks::CreateTaskParams;
use crate::backend::util::{json_field_string, json_i64, json_text, sanitize_filename};
use crate::backend::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Uc,
    Quark,
    Baidu,
    Xunlei,
}

impl Platform {
    pub fn parse(raw: &str) -> ApiResult<Self> {
        match raw {
            "uc" => Ok(Platform::Uc),
            "quark" => Ok(Platform::Quark),
            "baidu" => Ok(Platform::Baidu),
            "xunlei" => Ok(Platform::Xunlei),
            _ => Err(ApiError::bad_request("不支持的网盘类型")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Uc => "uc",
            Platform::Quark => "quark",
            Platform::Baidu => "baidu",
            Platform::Xunlei => "xunlei",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Platform::Uc => "UC",
            Platform::Quark => "夸克",
            Platform::Baidu => "百度",
            Platform::Xunlei => "迅雷",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveFile {
    pub fid: String,
    pub name: String,
    pub size: i64,
    pub file: bool,
    #[serde(default)]
    pub format_type: String,
    #[serde(default)]
    pub share_fid_token: String,
    #[serde(default)]
    pub parent_id: String,
}

pub struct ResolvedDownload {
    pub url: String,
    pub headers: Value,
}

/// `/api/cloud/*` 通用接口支持的平台名称（夸克 / 百度 / 迅雷）。
pub fn platform_name(platform: &str) -> ApiResult<&'static str> {
    match Platform::parse(platform)? {
        Platform::Quark => Ok("夸克"),
        Platform::Baidu => Ok("百度"),
        Platform::Xunlei => Ok("迅雷"),
        Platform::Uc => Err(ApiError::bad_request("不支持的网盘类型")),
    }
}

pub fn required_field(value: &Value, key: &str) -> ApiResult<String> {
    let result = json_text(value, key);
    if result.is_empty() {
        Err(ApiError::bad_request(format!(
            "网盘会话缺少 {key}，请重新解析"
        )))
    } else {
        Ok(result)
    }
}

pub fn parse_link(input: &str) -> ApiResult<(String, String, String, String)> {
    let raw = regex::Regex::new(r#"https?://[^\s<>「」《》]+"#)
        .unwrap()
        .find(input)
        .map(|m| m.as_str().trim_end_matches(['，', '。', ')', '）']))
        .unwrap_or(input.trim());
    let url = Url::parse(raw).map_err(|_| ApiError::bad_request("分享链接格式不正确"))?;
    let host = url.host_str().unwrap_or("");
    let platform = match host {
        "pan.quark.cn" => "quark",
        "pan.baidu.com" | "yun.baidu.com" => "baidu",
        "pan.xunlei.com" => "xunlei",
        "drive.uc.cn" | "fast.uc.cn" => "uc",
        _ => {
            return Err(ApiError::bad_request(
                "支持 UC、夸克、百度和迅雷的官方分享链接",
            ))
        }
    };
    let id = url
        .path()
        .strip_prefix("/s/")
        .filter(|s| !s.is_empty())
        .map(|s| s.split('/').next().unwrap().to_string())
        .or_else(|| {
            url.query_pairs().find(|(k, _)| k == "surl").map(|(_, v)| {
                if platform == "baidu" {
                    format!("1{v}")
                } else {
                    v.into_owned()
                }
            })
        })
        .ok_or_else(|| ApiError::bad_request("链接中缺少分享 ID"))?;
    let passcode = url
        .query_pairs()
        .find(|(k, _)| matches!(k.as_ref(), "pwd" | "passcode" | "pass_code"))
        .map(|(_, v)| v.into_owned())
        .or_else(|| {
            regex::Regex::new(r"(?:提取码|访问码|密码)\s*[:：]?\s*([A-Za-z0-9]{4})")
                .unwrap()
                .captures(input)
                .map(|c| c[1].to_string())
        })
        .or_else(|| {
            url.fragment()
                .filter(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_alphanumeric()))
                .map(str::to_string)
        })
        .unwrap_or_default();
    let canonical_host = match platform {
        "baidu" => "pan.baidu.com",
        "quark" => "pan.quark.cn",
        "xunlei" => "pan.xunlei.com",
        _ => host,
    };
    let mut link = Url::parse(&format!("https://{canonical_host}/s/{id}"))
        .map_err(|_| ApiError::bad_request("分享 ID 格式不正确"))?;
    if !passcode.is_empty() {
        link.query_pairs_mut().append_pair("pwd", &passcode);
    }
    Ok((platform.to_string(), id, passcode, link.to_string()))
}

pub async fn parse(client: &Client, input: &str, credential: &Value) -> ApiResult<Value> {
    let (platform, share_id, passcode, share_link) = parse_link(input)?;
    platform_name(&platform)?;
    let mut session = json!({ "passcode": passcode, "cookies": json_text(credential, "cookie") });
    match platform.as_str() {
        "quark" => quark::create_session(client, &share_id, &passcode, &mut session).await?,
        "baidu" => baidu::create_session(client, &share_id, &passcode, &mut session).await?,
        "xunlei" => {}
        _ => unreachable!(),
    }
    let files = list_folder(client, &platform, &share_id, None, &mut session, credential).await?;
    Ok(json!({
        "platform": platform,
        "shareId": share_id,
        "shareLink": share_link,
        "pdirFid": null,
        "files": files,
        "session": session,
        "cookieUsed": !json_text(credential, "cookie").is_empty()
            || !json_text(credential, "authorization").is_empty()
    }))
}

pub async fn list_folder(
    client: &Client,
    platform: &str,
    share_id: &str,
    parent: Option<&str>,
    session: &mut Value,
    credential: &Value,
) -> ApiResult<Vec<DriveFile>> {
    platform_name(platform)?;
    let mut files = Vec::new();
    let mut page_token = String::new();
    let mut seen_tokens = HashSet::new();
    for page in 1..=100 {
        match platform {
            "quark" => {
                let (page_files, has_more) = quark::list_page(
                    client,
                    share_id,
                    parent,
                    page,
                    files.len(),
                    session,
                    credential,
                )
                .await?;
                files.extend(page_files);
                if !has_more {
                    return Ok(files);
                }
            }
            "baidu" => {
                let (page_files, has_more) =
                    baidu::list_page(client, share_id, parent, page, files.len(), session).await?;
                files.extend(page_files);
                if !has_more {
                    return Ok(files);
                }
            }
            "xunlei" => {
                let (page_files, next) =
                    xunlei::list_page(client, share_id, parent, &page_token, session, credential)
                        .await?;
                files.extend(page_files);
                if next.is_empty() {
                    return Ok(files);
                }
                if !seen_tokens.insert(next.clone()) {
                    return Err(ApiError::internal("迅雷分页令牌重复，目录未读取完整"));
                }
                page_token = next;
            }
            _ => unreachable!(),
        }
    }
    Err(ApiError::internal(
        "目录超过 100 页，已停止读取；请缩小下载目录",
    ))
}

pub async fn resolve(
    client: &Client,
    platform: &str,
    share_id: &str,
    session: &Value,
    file: &DriveFile,
    credential: &Value,
) -> ApiResult<ResolvedDownload> {
    platform_name(platform)?;
    if !file.file {
        return Err(ApiError::bad_request("请选择文件下载"));
    }
    let (url, headers) = match platform {
        "quark" => quark::resolve_download(client, share_id, session, file, credential).await?,
        "baidu" => baidu::resolve_download(client, share_id, session, file).await?,
        "xunlei" => xunlei::resolve_download(client, share_id, session, file, credential).await?,
        _ => unreachable!(),
    };
    let parsed = Url::parse(&url).map_err(|_| ApiError::internal("官方接口返回了无效直链"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ApiError::internal("官方接口返回了非 HTTP 下载地址"));
    }
    Ok(ResolvedDownload { url, headers })
}

// ---------- 路由层编排服务（夸克/百度/迅雷 + UC） ----------

fn load_cloud_credential(state: &AppState, platform: &str) -> ApiResult<Value> {
    let db = lock_db(&state.db)?;
    settings::get_cloud_credential(&db, &state.paths.data_dir, platform)
}

pub async fn parse_cloud_share(state: &AppState, link: &str) -> ApiResult<Value> {
    let (platform, _, _, _) = parse_link(link)?;
    let credential = load_cloud_credential(state, &platform)?;
    parse(&state.client, link, &credential).await
}

pub async fn list_cloud_folder(state: &AppState, body: &mut Value) -> ApiResult<Value> {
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
    let files = list_folder(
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

pub async fn create_cloud_download(state: &AppState, body: &Value) -> ApiResult<TaskDto> {
    let platform = json_text(body, "platform");
    platform_name(&platform)?;
    let share_id = json_text(body, "shareId");
    let share_link = json_text(body, "shareLink");
    let (link_platform, link_id, _, _) = parse_link(&share_link)?;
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
    let credential = load_cloud_credential(state, &platform)?;
    let resolved = resolve(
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
        })
        .await
}

pub async fn redownload_cloud_task(state: &AppState, id: i64) -> ApiResult<TaskDto> {
    let task = state
        .tasks
        .get(id)?
        .ok_or_else(|| ApiError::not_found("任务不存在"))?;
    platform_name(&task.source)?;
    let meta = &task.metadata["cloud"];
    let link = json_text(meta, "shareLink");
    let mut url = Url::parse(&link).map_err(|_| ApiError::bad_request("任务缺少原始分享链接"))?;
    let passcode = json_text(meta, "passcode");
    if !passcode.is_empty() {
        url.query_pairs_mut().clear().append_pair("pwd", &passcode);
    }
    let credential = load_cloud_credential(state, &task.source)?;
    let mut parsed = parse(&state.client, url.as_str(), &credential).await?;
    let parent = json_text(meta, "parentId");
    let file_id = json_text(&meta["file"], "fid");
    let file = if parent.is_empty() {
        parsed["files"]
            .as_array()
            .and_then(|a| a.iter().find(|f| json_text(f, "fid") == file_id))
            .cloned()
    } else {
        let files = list_folder(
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
    create_cloud_download(state, &parsed).await
}

pub async fn parse_uc_share(state: &AppState, body: &Value) -> ApiResult<Value> {
    let object = body.as_object();
    let Some(share_link) = object
        .and_then(|o| o.get("shareLink"))
        .and_then(Value::as_str)
    else {
        return Err(ApiError::bad_request("缺少分享链接"));
    };
    let supplied = object
        .and_then(|o| o.get("cookie"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let saved = {
        let db = lock_db(&state.db)?;
        settings::get_uc_cookie(&db, &state.paths.data_dir)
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

pub async fn list_uc_folder(state: &AppState, body: &Value) -> ApiResult<Value> {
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
        settings::get_uc_cookie(&db, &state.paths.data_dir)
    };
    let (cookies, ctoken) = cookies::merge_cookies_with_ctoken(cookies, &saved, ctoken);
    let files = uc::list_folder(&state.client, share_id, stoken, pdir, &ctoken, &cookies)
        .await
        .map_err(ApiError::internal)?;
    Ok(json!({ "files": files }))
}

pub async fn create_uc_download(state: &AppState, body: &Value) -> ApiResult<TaskDto> {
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
        settings::get_uc_cookie(&db, &state.paths.data_dir)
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
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::{parse_link, platform_name, Platform};

    #[test]
    fn parses_all_four_platforms_and_rejects_unknown_hosts() {
        assert_eq!(Platform::parse("uc").unwrap().display_name(), "UC");
        assert_eq!(platform_name("quark").unwrap(), "夸克");
        assert!(platform_name("uc").is_err());

        let (p, id, pass, canonical) = parse_link("https://drive.uc.cn/s/ucMock123").unwrap();
        assert_eq!(
            (p.as_str(), id.as_str(), pass.as_str()),
            ("uc", "ucMock123", "")
        );
        assert_eq!(canonical, "https://drive.uc.cn/s/ucMock123");

        let (p, id, pass, _) =
            parse_link("分享 https://pan.quark.cn/s/qMock 提取码：x9y8").unwrap();
        assert_eq!(
            (p.as_str(), id.as_str(), pass.as_str()),
            ("quark", "qMock", "x9y8")
        );

        assert!(parse_link("https://drive.uc.cn.evil.example/s/id").is_err());
    }
}
