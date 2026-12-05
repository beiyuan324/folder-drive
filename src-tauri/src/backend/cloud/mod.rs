//! 官方网盘适配器，负责分享会话、目录和下载地址。

pub mod baidu;
pub mod cookies;
pub mod http;
pub mod quark;
pub mod uc;
pub mod xunlei;

use std::collections::HashSet;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::util::json_text;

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
