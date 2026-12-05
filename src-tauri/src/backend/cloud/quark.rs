//! 夸克网盘官方分享接口实现。

use reqwest::{Client, Method};
use serde_json::{json, Value};

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::util::{json_i64, json_text};

use super::cookies::merge_cookies;
use super::http::{official_json_response, web_request};
use super::{required_field, DriveFile};

const QUARK_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/3.20.0 Chrome/112.0.5615.165 Electron/24.1.3.8 Safari/537.36 Channel/pckk_other_ch";

pub async fn create_session(
    client: &Client,
    share_id: &str,
    passcode: &str,
    session: &mut Value,
) -> ApiResult<()> {
    let cookie = required_field(session, "cookies")?;
    let data = official_json_response(
        web_request(
            client,
            Method::POST,
            "https://drive-h.quark.cn/1/clouddrive/share/sharepage/token?pr=ucpro&fr=pc&uc_param_str=",
            &cookie,
            "quark",
        )
        .json(&json!({
            "pwd_id": share_id,
            "passcode": passcode,
            "support_visit_limit_private_share": true
        })),
        "quark",
    )
    .await?;
    session["stoken"] = json!(required_field(&data["data"], "stoken")?);
    Ok(())
}

pub async fn list_page(
    client: &Client,
    share_id: &str,
    parent: Option<&str>,
    page: usize,
    accumulated_len: usize,
    session: &mut Value,
    credential: &Value,
) -> ApiResult<(Vec<DriveFile>, bool)> {
    let cookie = merge_cookies(
        &json_text(session, "cookies"),
        &json_text(credential, "cookie"),
    );
    session["cookies"] = json!(cookie);
    let data = official_json_response(
        web_request(
            client,
            Method::GET,
            "https://drive-h.quark.cn/1/clouddrive/share/sharepage/detail",
            &cookie,
            "quark",
        )
        .query(&[
            ("pr", "ucpro"),
            ("fr", "pc"),
            ("ver", "2"),
            ("pwd_id", share_id),
            ("stoken", &required_field(session, "stoken")?),
            ("pdir_fid", parent.unwrap_or("0")),
            ("_page", &page.to_string()),
            ("_size", "50"),
            ("_fetch_total", "1"),
            ("_fetch_share", "1"),
            ("_sort", "file_type:asc,file_name:asc"),
        ]),
        "quark",
    )
    .await?;

    let list = data["data"]["list"]
        .as_array()
        .ok_or_else(|| ApiError::internal("官方接口缺少文件列表，请重新解析"))?;
    let mut page_files = Vec::with_capacity(list.len());
    for item in list {
        let is_file = item["file"].as_bool().unwrap_or(item["dir"] != true);
        let fid = json_text(item, "fid");
        let name = json_text(item, "file_name");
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

    let total = data
        .pointer("/metadata/_total")
        .or_else(|| data.pointer("/data/metadata/_total"))
        .and_then(|v| json_i64(Some(v)));
    let next_total = accumulated_len + page_files.len();
    let has_more = list.len() >= 50 && !total.is_some_and(|n| n > 0 && next_total as i64 >= n);
    Ok((page_files, has_more))
}

pub async fn resolve_download(
    client: &Client,
    share_id: &str,
    session: &Value,
    file: &DriveFile,
    credential: &Value,
) -> ApiResult<(String, Value)> {
    let cookie = merge_cookies(
        &json_text(session, "cookies"),
        &json_text(credential, "cookie"),
    );
    let data = official_json_response(
        web_request(
            client,
            Method::POST,
            "https://drive-pc.quark.cn/1/clouddrive/file/download?entry=ft&fr=pc&pr=ucpro",
            &cookie,
            "quark",
        )
        .header("User-Agent", QUARK_UA)
        .json(&json!({
            "fids": [file.fid],
            "fids_token": [file.share_fid_token],
            "pwd_id": share_id,
            "stoken": required_field(session, "stoken")?
        })),
        "quark",
    )
    .await?;
    let item = data["data"]
        .as_array()
        .and_then(|a| a.iter().find(|v| json_text(v, "fid") == file.fid))
        .ok_or_else(|| ApiError::internal("夸克未返回所选文件的下载地址"))?;
    Ok((
        required_field(item, "download_url")?,
        json!({ "User-Agent": QUARK_UA, "Referer": "https://pan.quark.cn/", "Cookie": cookie }),
    ))
}
