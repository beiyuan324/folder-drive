//! 网盘 Cookie 字符串权威解析、读取、合并与同步工具。

use reqwest::header::{HeaderMap, SET_COOKIE};

/// 从响应头提取全部 `Set-Cookie` 文本。
pub fn set_cookie_parts(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(|s| s.to_string()))
        .collect()
}

/// 解析 `a=1; b=2` 为有序 name→value 列表（保持原顺序，同名后者覆盖前者）。
pub fn parse_cookie_pairs(cookies: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for part in cookies.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(existing) = pairs.iter_mut().find(|(n, _)| n == name) {
            existing.1 = value.to_string();
        } else {
            pairs.push((name.to_string(), value.to_string()));
        }
    }
    pairs
}

/// 读取 Cookie 字符串中的指定值。
pub fn cookie_value(cookies: &str, name: &str) -> Option<String> {
    parse_cookie_pairs(cookies)
        .into_iter()
        .find_map(|(cookie_name, value)| (cookie_name == name).then_some(value))
}

fn format_cookie_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(n, v)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn set_cookie_value(cookies: &str, name: &str, value: &str) -> String {
    let mut pairs = parse_cookie_pairs(cookies);
    if let Some(existing) = pairs
        .iter_mut()
        .find(|(cookie_name, _)| cookie_name == name)
    {
        existing.1 = value.to_string();
    } else {
        pairs.push((name.to_string(), value.to_string()));
    }
    format_cookie_pairs(&pairs)
}

/// 将 `preferred` 中的 Cookie 同名值覆盖到 `base`，并保留 `preferred` 独有项。
/// 用于下载/列目录时强制采用最新保存的凭据，避免前端 keep-alive 旧会话继续用过期 Cookie。
pub fn merge_cookies(base: &str, preferred: &str) -> String {
    if preferred.trim().is_empty() {
        return base.trim().to_string();
    }
    if base.trim().is_empty() {
        return preferred.trim().to_string();
    }
    let mut pairs = parse_cookie_pairs(base);
    for (name, value) in parse_cookie_pairs(preferred) {
        if let Some(existing) = pairs.iter_mut().find(|(n, _)| *n == name) {
            existing.1 = value;
        } else {
            pairs.push((name, value));
        }
    }
    format_cookie_pairs(&pairs)
}

/// 合并 Cookie，并保证返回的 `ctoken` 与 Cookie 头中的值完全一致。
pub fn merge_cookies_with_ctoken(
    base: &str,
    preferred: &str,
    fallback_ctoken: &str,
) -> (String, String) {
    let merged = merge_cookies(base, preferred);
    let ctoken = cookie_value(preferred, "ctoken")
        .filter(|value| !value.is_empty())
        .or_else(|| (!fallback_ctoken.is_empty()).then(|| fallback_ctoken.to_string()))
        .or_else(|| cookie_value(&merged, "ctoken").filter(|value| !value.is_empty()));
    match ctoken {
        Some(ctoken) => (set_cookie_value(&merged, "ctoken", &ctoken), ctoken),
        None => (merged, String::new()),
    }
}

/// 合并分享页重定向过程中的 `Set-Cookie`（保留既有不覆盖已有字段行为）。
pub fn merge_set_cookies(cookies: &mut String, ctoken: &mut String, set_cookies: &[String]) {
    for cookie in set_cookies {
        let parts = cookie.split(';').next().unwrap_or("");
        let Some((name, value)) = parts.split_once('=') else {
            continue;
        };
        if name == "ctoken" {
            *ctoken = value.to_string();
        }
        if !name.is_empty() && !value.is_empty() && !cookies.contains(&format!("{name}=")) {
            if !cookies.is_empty() {
                cookies.push_str("; ");
            }
            cookies.push_str(parts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cookie_value, merge_cookies, merge_cookies_with_ctoken};

    #[test]
    fn merges_and_syncs_ctoken() {
        assert_eq!(merge_cookies("a=1; b=2", "b=9; c=3"), "a=1; b=9; c=3");
        assert_eq!(
            cookie_value("a=1; BDCLND=abc%3D%3D", "BDCLND").as_deref(),
            Some("abc%3D%3D")
        );
        let (cookies, ctoken) =
            merge_cookies_with_ctoken("ctoken=old; a=1", "ctoken=new; b=2", "old");
        assert_eq!(ctoken, "new");
        assert_eq!(cookie_value(&cookies, "ctoken").as_deref(), Some("new"));
    }
}
