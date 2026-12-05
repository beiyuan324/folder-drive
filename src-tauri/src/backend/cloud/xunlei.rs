//! 迅雷网盘官方分享接口与转存取链实现。

use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder};
use serde_json::{json, Value};

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::util::{encode_uri_component, json_i64, json_text};

use super::http::{official_json_response, BROWSER_UA};
use super::{required_field, DriveFile};

const XL_API: &str = "https://api-pan.xunlei.com/drive/v1";

fn xl_request(
    client: &Client,
    method: Method,
    endpoint: &str,
    credential: &Value,
) -> RequestBuilder {
    let mut request = client
        .request(method, format!("{XL_API}/{endpoint}"))
        .header("User-Agent", BROWSER_UA)
        .header("Referer", "https://pan.xunlei.com/")
        .header("Origin", "https://pan.xunlei.com")
        .header("X-Client-Id", "Xqp0kJBXWhwaTpB6");
    for (key, header) in [
        ("cookie", "Cookie"),
        ("authorization", "Authorization"),
        ("captchaToken", "X-Captcha-Token"),
        ("deviceId", "X-Device-Id"),
        ("clientVersion", "X-Client-Version"),
    ] {
        let value = json_text(credential, key);
        if !value.is_empty() {
            let value = if key == "authorization" && !value.starts_with("Bearer ") {
                format!("Bearer {value}")
            } else {
                value
            };
            request = request.header(header, value);
        }
    }
    request
}

pub async fn list_page(
    client: &Client,
    share_id: &str,
    parent: Option<&str>,
    page_token: &str,
    session: &mut Value,
    credential: &Value,
) -> ApiResult<(Vec<DriveFile>, String)> {
    let endpoint = if parent.is_some() {
        "share/detail"
    } else {
        "share"
    };
    let data = official_json_response(
        xl_request(client, Method::GET, endpoint, credential).query(&[
            ("share_id", share_id),
            ("pass_code", &json_text(session, "passcode")),
            ("pass_code_token", &json_text(session, "pass_code_token")),
            ("parent_id", parent.unwrap_or("")),
            ("page_token", page_token),
            ("limit", "100"),
            ("space", ""),
            ("scene", "NORMAL"),
        ]),
        "xunlei",
    )
    .await?;
    if let Some(token) = data.get("pass_code_token").and_then(Value::as_str) {
        session["pass_code_token"] = json!(token);
    }

    let list = data["files"]
        .as_array()
        .ok_or_else(|| ApiError::internal("官方接口缺少文件列表，请重新解析"))?;
    let mut page_files = Vec::with_capacity(list.len());
    for item in list {
        let is_file = item["kind"] != "drive#folder";
        let fid = json_text(item, "id");
        let name = json_text(item, "name");
        if fid.is_empty() || name.is_empty() {
            return Err(ApiError::internal("官方文件条目缺少 ID 或名称"));
        }
        page_files.push(DriveFile {
            fid,
            name,
            size: json_i64(Some(&item["size"])).unwrap_or(0),
            file: is_file,
            format_type: json_text(item, "format_type"),
            share_fid_token: json_text(item, "share_fid_token"),
            parent_id: parent.unwrap_or("").to_string(),
        });
    }
    Ok((page_files, json_text(&data, "next_page_token")))
}

pub async fn resolve_download(
    client: &Client,
    share_id: &str,
    session: &Value,
    file: &DriveFile,
    credential: &Value,
) -> ApiResult<(String, Value)> {
    let data = official_json_response(
        xl_request(client, Method::GET, "share/file_info", credential).query(&[
            ("share_id", share_id),
            ("file_id", file.fid.as_str()),
            ("pass_code", &json_text(session, "passcode")),
            ("pass_code_token", &json_text(session, "pass_code_token")),
            ("folder_id", file.parent_id.as_str()),
            ("space", ""),
        ]),
        "xunlei",
    )
    .await?;
    let info = data.get("file_info").unwrap_or(&data);
    let returned_id = json_text(info, "id");
    if !returned_id.is_empty() && returned_id != file.fid {
        return Err(ApiError::internal("迅雷返回的文件 ID 与所选文件不一致"));
    }
    let mut direct = json_text(info, "web_content_link");
    if direct.is_empty() {
        direct = restore_and_fetch_url(client, share_id, session, file, credential).await?;
    }
    Ok((
        direct,
        json!({ "User-Agent": BROWSER_UA, "Referer": "https://pan.xunlei.com/" }),
    ))
}

fn restore_field<'a>(data: &'a Value, field: &str) -> Option<&'a Value> {
    [
        data,
        &data["params"],
        &data["task"],
        &data["task"]["params"],
    ]
    .iter()
    .find_map(|v| v.get(field))
}

fn restored_id(data: &Value, fid: &str) -> Option<String> {
    let raw = restore_field(data, "trace_file_ids")
        .or_else(|| restore_field(data, "restore_file_ids"))?;
    let mapping: Value = if let Some(s) = raw.as_str() {
        serde_json::from_str(s).ok()?
    } else {
        raw.clone()
    };
    let value = mapping.get(fid)?;
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => a.first()?.as_str().map(str::to_string),
        Value::Object(o) if o.len() == 1 => o.values().next()?.as_str().map(str::to_string),
        _ => None,
    }
}

async fn restore_and_fetch_url(
    client: &Client,
    share_id: &str,
    session: &Value,
    file: &DriveFile,
    credential: &Value,
) -> ApiResult<String> {
    if json_text(credential, "authorization").is_empty() {
        return Err(ApiError::bad_request(
            "迅雷普通分享需要转存后取链，请在设置中填写官网 Authorization",
        ));
    }
    let mut data = official_json_response(
        xl_request(client, Method::POST, "share/restore", credential).json(&json!({
            "parent_id": "",
            "share_id": share_id,
            "pass_code_token": required_field(session, "pass_code_token")?,
            "ancestor_ids": [],
            "file_ids": [file.fid],
            "specify_parent_id": true
        })),
        "xunlei",
    )
    .await?;
    let task_id = restore_field(&data, "restore_task_id")
        .or_else(|| restore_field(&data, "task_id"))
        .or_else(|| data.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut target = restored_id(&data, &file.fid);
    let mut complete = task_id.is_empty() && target.is_some();
    for _ in 0..60 {
        let phase = restore_field(&data, "phase")
            .or_else(|| restore_field(&data, "restore_status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if matches!(phase, "ERROR" | "PHASE_TYPE_ERROR" | "RESTORE_ERROR") {
            return Err(ApiError::internal(
                "迅雷官方转存任务失败，请在官网检查空间和文件状态",
            ));
        }
        if matches!(
            phase,
            "COMPLETE" | "PHASE_TYPE_COMPLETE" | "RESTORE_COMPLETE"
        ) {
            if target.is_none() {
                return Err(ApiError::internal(
                    "迅雷转存结果缺少所选文件的映射，已停止取链",
                ));
            }
            complete = true;
            break;
        }
        if task_id.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        data = official_json_response(
            xl_request(
                client,
                Method::GET,
                &format!("tasks/{}", encode_uri_component(&task_id)),
                credential,
            ),
            "xunlei",
        )
        .await?;
        target = restored_id(&data, &file.fid).or(target);
    }
    if !complete {
        return Err(ApiError::internal(
            "迅雷转存尚未完成，请在官网检查任务后重试",
        ));
    }
    let id = target.ok_or_else(|| {
        ApiError::internal("迅雷转存未返回所选文件的 ID，请在官网检查转存任务后重试")
    })?;
    let data = official_json_response(
        xl_request(
            client,
            Method::GET,
            &format!("files/{}", encode_uri_component(&id)),
            credential,
        )
        .query(&[("space", ""), ("usage", "CONSUME")]),
        "xunlei",
    )
    .await?;
    if required_field(&data, "id")? != id {
        return Err(ApiError::internal("迅雷转存文件 ID 与下载结果不一致"));
    }
    required_field(&data, "web_content_link")
}
