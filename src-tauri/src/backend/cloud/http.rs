//! 官网接口 HTTP 公共客户端构造与错误分类。

use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder};
use serde_json::Value;

use crate::backend::error::{ApiError, ApiResult};
use crate::backend::http_client_builder;
use crate::backend::util::json_text;

use super::platform_name;

pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn no_redirect_client() -> Result<Client, String> {
    http_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())
}

pub fn web_request(
    client: &Client,
    method: Method,
    url: &str,
    cookie: &str,
    platform: &str,
) -> RequestBuilder {
    let origin = if platform == "quark" {
        "https://pan.quark.cn"
    } else {
        "https://pan.baidu.com"
    };
    client
        .request(method, url)
        .header("User-Agent", BROWSER_UA)
        .header("Cookie", cookie)
        .header("Referer", format!("{origin}/"))
        .header("Origin", origin)
}

pub async fn official_json_response(request: RequestBuilder, platform: &str) -> ApiResult<Value> {
    let name = platform_name(platform)?;
    let res = request
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("{name}接口请求失败: {e}")))?;
    let status = res.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(ApiError::with_kind(
            403,
            "官方接口拒绝访问，请更新该网盘的登录凭据或校验令牌",
            "credential_expired",
        ));
    }
    if !status.is_success() {
        return Err(ApiError::internal(format!("官方接口返回 HTTP {status}")));
    }
    let data: Value = res
        .json()
        .await
        .map_err(|_| ApiError::internal("官方接口未返回 JSON，可能需要在官网完成登录或验证码"))?;
    let code = json_text(
        &data,
        match platform {
            "quark" => "code",
            "baidu" => "errno",
            _ => "error_code",
        },
    );
    if !code.is_empty() && code != "0" || data.get("error").is_some_and(|v| !v.is_null() && v != "")
    {
        let message = [
            "error_description",
            "errmsg",
            "show_msg",
            "message",
            "msg",
            "error",
        ]
        .iter()
        .find_map(|k| data[*k].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("官方接口返回业务错误");
        let message = format!("{}: {message}（{code}）", platform_name(platform)?);
        if platform == "quark" && code == "31001"
            || platform == "baidu" && code == "-6"
            || platform == "xunlei" && matches!(code.as_str(), "9" | "16")
        {
            return Err(ApiError::with_kind(403, message, "credential_expired"));
        }
        return Err(ApiError::internal(message));
    }
    Ok(data)
}
