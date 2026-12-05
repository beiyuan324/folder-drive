//! 百度网盘官方分享接口实现。

use reqwest::{Client, Method};
use serde_json::{json, Value};

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::util::{json_i64, json_text};

use super::cookies::{cookie_value, merge_cookies};
use super::http::{official_json_response, web_request};
use super::{required_field, DriveFile};

pub async fn create_session(
    client: &Client,
    share_id: &str,
    passcode: &str,
    session: &mut Value,
) -> ApiResult<()> {
    let mut cookie = required_field(session, "cookies")?;
    let tpl = official_json_response(
        web_request(
            client,
            Method::GET,
            "https://pan.baidu.com/api/gettemplatevariable",
            &cookie,
            "baidu",
        )
        .query(&[
            ("clienttype", "0"),
            ("app_id", "250528"),
            ("web", "1"),
            ("fields", r#"["bdstoken"]"#),
        ]),
        "baidu",
    )
    .await?;
    let bdstoken = required_field(&tpl["result"], "bdstoken")?;
    session["bdstoken"] = json!(bdstoken);
    if !passcode.is_empty() {
        let data = official_json_response(
            web_request(
                client,
                Method::POST,
                "https://pan.baidu.com/share/verify",
                &cookie,
                "baidu",
            )
            .query(&[
                ("surl", share_id.strip_prefix('1').unwrap_or(share_id)),
                ("bdstoken", &bdstoken),
                ("web", "1"),
                ("clienttype", "0"),
            ])
            .form(&[("pwd", passcode), ("vcode", ""), ("vcode_str", "")]),
            "baidu",
        )
        .await?;
        let randsk = required_field(&data, "randsk")?;
        cookie = merge_cookies(&cookie, &format!("BDCLND={randsk}"));
        session["sekey"] = json!(percent_encoding::percent_decode_str(&randsk)
            .decode_utf8_lossy()
            .into_owned());
        session["cookies"] = json!(cookie);
    } else {
        let sekey = cookie_value(&cookie, "BDCLND")
            .map(|s| {
                percent_encoding::percent_decode_str(&s)
                    .decode_utf8_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        session["sekey"] = json!(sekey);
    }
    Ok(())
}

pub async fn list_page(
    client: &Client,
    share_id: &str,
    parent: Option<&str>,
    page: usize,
    accumulated_len: usize,
    session: &mut Value,
) -> ApiResult<(Vec<DriveFile>, bool)> {
    let data = official_json_response(
        web_request(
            client,
            Method::POST,
            "https://pan.baidu.com/share/wxlist?channel=weixin&version=2.9.6&clienttype=25&web=1",
            &required_field(session, "cookies")?,
            "baidu",
        )
        .form(&[
            ("shorturl", share_id),
            ("pwd", &json_text(session, "passcode")),
            ("dir", parent.unwrap_or("/")),
            ("root", if parent.is_none() { "1" } else { "0" }),
            ("page", &page.to_string()),
            ("num", "100"),
            ("order", "filename"),
        ]),
        "baidu",
    )
    .await?;
    for key in ["uk", "shareid", "seckey"] {
        if !json_text(&data["data"], key).is_empty() {
            session[if key == "seckey" { "sekey" } else { key }] = data["data"][key].clone();
        }
    }
    let list = data["data"]["list"]
        .as_array()
        .ok_or_else(|| ApiError::internal("官方接口缺少文件列表，请重新解析"))?;
    let mut page_files = Vec::with_capacity(list.len());
    for item in list {
        let is_file = json_i64(Some(&item["isdir"])).unwrap_or(0) != 1;
        let fid = if is_file {
            json_text(item, "fs_id")
        } else {
            json_text(item, "path")
        };
        let name = json_text(item, "server_filename");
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

    let has_more = if let Some(more) = data["data"].get("has_more") {
        more.as_bool()
            .unwrap_or_else(|| json_i64(Some(more)).unwrap_or(0) != 0)
    } else {
        let total = data
            .pointer("/metadata/_total")
            .or_else(|| data.pointer("/data/metadata/_total"))
            .and_then(|v| json_i64(Some(v)));
        let next_total = accumulated_len + page_files.len();
        list.len() >= 100 && !total.is_some_and(|n| n > 0 && next_total as i64 >= n)
    };
    Ok((page_files, has_more))
}

pub async fn resolve_download(
    client: &Client,
    share_id: &str,
    session: &Value,
    file: &DriveFile,
) -> ApiResult<(String, Value)> {
    let cookie = required_field(session, "cookies")?;
    let config = official_json_response(
        web_request(
            client,
            Method::GET,
            "https://pan.baidu.com/share/tplconfig",
            &cookie,
            "baidu",
        )
        .query(&[
            ("surl", share_id),
            ("fields", "sign,timestamp"),
            ("bdstoken", &required_field(session, "bdstoken")?),
            ("web", "1"),
            ("clienttype", "0"),
            ("app_id", "250528"),
        ]),
        "baidu",
    )
    .await?;
    let sign = required_field(&config["data"], "sign")?;
    let timestamp = required_field(&config["data"], "timestamp")?;
    let fid = file
        .fid
        .parse::<u64>()
        .map_err(|_| ApiError::bad_request("百度文件 ID 格式错误"))?;
    let data = official_json_response(
        web_request(
            client,
            Method::POST,
            "https://pan.baidu.com/api/sharedownload",
            &cookie,
            "baidu",
        )
        .query(&[
            ("sign", sign.as_str()),
            ("timestamp", timestamp.as_str()),
            ("web", "1"),
            ("clienttype", "5"),
            ("channel", "chunlei"),
            ("app_id", "250528"),
            ("bdstoken", &required_field(session, "bdstoken")?),
        ])
        .form(&[
            ("encrypt", "0".to_string()),
            ("timestamp", timestamp.clone()),
            (
                "extra",
                json!({"sekey": json_text(session, "sekey")}).to_string(),
            ),
            ("fid_list", json!([fid]).to_string()),
            ("primaryid", required_field(session, "shareid")?),
            ("uk", required_field(session, "uk")?),
            ("product", "share".to_string()),
            ("type", "nolimit".to_string()),
        ]),
        "baidu",
    )
    .await?;
    let item = data["list"]
        .as_array()
        .and_then(|a| a.iter().find(|v| json_text(v, "fs_id") == file.fid))
        .ok_or_else(|| ApiError::internal("百度未返回所选文件的下载地址"))?;
    Ok((
        required_field(item, "dlink")?,
        json!({ "User-Agent": "netdisk;P2SP;3.0.20.138", "Referer": "https://pan.baidu.com/", "Cookie": cookie }),
    ))
}
