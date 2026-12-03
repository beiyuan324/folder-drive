//! 通用工具：
//! 路径规范化、唯一化、越界防护、文件名校验与清洗、JSON 标量提取、随机值、MIME 推断、目录扫描等。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use percent_encoding::{percent_encode, AsciiSet, NON_ALPHANUMERIC};
use rand_core::{OsRng, RngCore};
use serde_json::Value;

use super::error::{ApiError, ApiResult};
use super::winutil::strip_verbatim;

pub fn direct_client() -> reqwest::Client {
    super::http_client_builder()
        .no_proxy()
        .build()
        .expect("reqwest client")
}

/// 生成系统密码学随机 u64。
pub fn random_u64() -> u64 {
    OsRng.next_u64()
}

/// 生成指定字节长度的十六进制随机字符串。
pub fn random_hex(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 当前时间 ISO 8601（毫秒 + Z），对标 new Date().toISOString()
pub fn now_iso() -> String {
    format_iso(time::OffsetDateTime::now_utc())
}

fn format_iso(date: time::OffsetDateTime) -> String {
    let date = date.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        date.year(),
        u8::from(date.month()),
        date.day(),
        date.hour(),
        date.minute(),
        date.second(),
        date.millisecond(),
    )
}

/// 当前毫秒时间戳
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 提取 JSON 对象指定键的文本值（兼容字符串与数字）。
pub fn json_text(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// 从任意 JSON 值提取可选字符串（字符串或数字）。
pub fn json_value_string(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// 与旧 JSON 请求字段行为一致的非空字符串转换（Null -> "null"）。
pub fn json_field_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        _ => value.to_string(),
    }
}

pub fn json_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(|v| match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|v| v as i64)),
        Value::String(s) => s.parse::<i64>().ok(),
        _ => None,
    })
}

pub fn json_u64(value: Option<&Value>) -> Option<u64> {
    value.and_then(|v| match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|v| v.max(0.0) as u64)),
        Value::String(s) => s.parse::<u64>().ok(),
        _ => None,
    })
}

fn is_windows_reserved_char(c: char) -> bool {
    matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

/// 校验文件/目录名称合法性（1..=255 字符，非 `.`/`..`，不含 Windows 保留字符）。
pub fn is_valid_filename(name: &str) -> bool {
    let count = name.chars().count();
    (1..=255).contains(&count)
        && !matches!(name, "." | "..")
        && !name.chars().any(is_windows_reserved_char)
}

/// 将 Windows 保留字符替换为 `_`（保留已有字符长度与首尾空白，用于离线多文件目录名）。
pub fn replace_windows_reserved_chars(raw: &str) -> String {
    raw.chars()
        .map(|c| if is_windows_reserved_char(c) { '_' } else { c })
        .collect()
}

/// 清洗外部来源文件名：取 basename、将控制字符与保留字符转为 `_`、去掉尾随点与空格。
pub fn sanitize_filename(raw: &str) -> String {
    basename_of(raw)
        .chars()
        .map(|c| {
            if c.is_control() || is_windows_reserved_char(c) {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_string()
}

/// 路径统一用正斜杠存储（Windows 下也如此），FS 操作前再还原
pub fn norm_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// 规范化字符串形式的路径（已含正斜杠）
pub fn norm_str(p: &str) -> String {
    p.replace('\\', "/")
}

/// 将相对路径解析到当前工作目录。
pub fn resolve_path(raw: &str) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// 解析实际路径，同时去除 Windows verbatim 前缀，保持数据库路径格式一致。
pub fn canonical_path(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::fs::canonicalize(path)?;
    Ok(strip_verbatim(&path))
}

/// 判断 target 是否位于 root 内（大小写不敏感，Windows 语义）。
/// 返回 target 相对 root 的后缀（target==root 时为 ""）。
pub fn relative_suffix(root: &str, target: &str) -> Option<String> {
    let root = norm_str(root);
    let root = root.trim_end_matches('/');
    if root.is_empty() {
        return Some(target.to_string());
    }
    let mut remaining = Some(target);
    for component in root.split('/') {
        let part = remaining?;
        let (actual, next) = match part.find(['/', '\\']) {
            Some(index) => (&part[..index], Some(&part[index + 1..])),
            None => (part, None),
        };
        if component.to_lowercase() != actual.to_lowercase() {
            return None;
        }
        remaining = next;
    }
    Some(remaining.unwrap_or("").to_string())
}

/// 检查实际路径及最近的已存在父目录，防止重解析点指向存储根目录之外。
pub fn assert_inside(root: &Path, target: &Path) -> ApiResult<()> {
    let relative = relative_suffix(&norm_path(root), &norm_path(target))
        .ok_or_else(|| ApiError::bad_request("非法路径"))?;
    if Path::new(&relative)
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(ApiError::bad_request("非法路径"));
    }
    let root = canonical_path(root).map_err(|err| ApiError::from_io(&err))?;
    let mut existing = target;
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                existing = existing
                    .parent()
                    .ok_or_else(|| ApiError::bad_request("非法路径"))?;
            }
            Err(err) => return Err(ApiError::from_io(&err)),
        }
    }
    let existing = canonical_path(existing).map_err(|err| ApiError::from_io(&err))?;
    if relative_suffix(&norm_path(&root), &norm_path(&existing)).is_none() {
        return Err(ApiError::bad_request("非法路径"));
    }
    Ok(())
}

fn is_cross_device(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(17) || err.kind() == std::io::ErrorKind::CrossesDevices
}

/// 跨卷移动（跨卷时降级为复制+删除）。
pub fn move_path(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(err) if is_cross_device(&err) => {
            std::fs::copy(src, dest)?;
            std::fs::remove_file(src)
        }
        Err(err) => Err(err),
    }
}

/// 若重名则追加 (1)、(2)…，返回可用且唯一的路径（对标 uniquePath）
pub fn unique_path(file_path: &Path) -> PathBuf {
    if !file_path.exists() {
        return file_path.to_path_buf();
    }
    let dir = file_path.parent().unwrap_or(Path::new("."));
    let stem = file_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = file_path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1.. {
        let candidate = dir.join(format!("{} ({}){}", stem, i, ext));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

/// JS encodeURIComponent 兼容（不转义 A-Za-z0-9 -_.!~*'()，其余 UTF-8 百分号编码）
const JS_URI_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub fn encode_uri_component(s: &str) -> String {
    percent_encode(s.as_bytes(), JS_URI_SET).to_string()
}

/// multipart 文件名取 basename（对标 multer 的 path.basename 处理）
pub fn basename_of(name: &str) -> String {
    let name = name.replace('\\', "/");
    name.rsplit('/').next().unwrap_or(name.as_str()).to_string()
}

const MIME_MAP: &[(&str, &str)] = &[
    (".txt", "text/plain"),
    (".md", "text/markdown"),
    (".json", "application/json"),
    (".html", "text/html"),
    (".htm", "text/html"),
    (".css", "text/css"),
    (".js", "text/javascript"),
    (".mjs", "text/javascript"),
    (".cjs", "text/javascript"),
    (".ts", "text/typescript"),
    (".xml", "application/xml"),
    (".csv", "text/csv"),
    (".log", "text/plain"),
    (".ini", "text/plain"),
    (".yml", "text/yaml"),
    (".yaml", "text/yaml"),
    (".pdf", "application/pdf"),
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".svg", "image/svg+xml"),
    (".bmp", "image/bmp"),
    (".ico", "image/x-icon"),
    (".avif", "image/avif"),
    (".heic", "image/heic"),
    (".mp4", "video/mp4"),
    (".webm", "video/webm"),
    (".mkv", "video/x-matroska"),
    (".mov", "video/quicktime"),
    (".avi", "video/x-msvideo"),
    (".m4v", "video/x-m4v"),
    (".mp3", "audio/mpeg"),
    (".wav", "audio/wav"),
    (".flac", "audio/flac"),
    (".aac", "audio/aac"),
    (".ogg", "audio/ogg"),
    (".m4a", "audio/mp4"),
    (".opus", "audio/opus"),
    (".zip", "application/zip"),
    (".rar", "application/vnd.rar"),
    (".7z", "application/x-7z-compressed"),
    (".tar", "application/x-tar"),
    (".gz", "application/gzip"),
    (".bz2", "application/x-bzip2"),
    (".xz", "application/x-xz"),
    (".torrent", "application/x-bittorrent"),
    (".exe", "application/x-msdownload"),
    (".msi", "application/x-msi"),
    (".dll", "application/x-msdownload"),
    (".apk", "application/vnd.android.package-archive"),
    (".iso", "application/x-iso9660-image"),
    (".doc", "application/msword"),
    (
        ".docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (".xls", "application/vnd.ms-excel"),
    (
        ".xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (".ppt", "application/vnd.ms-powerpoint"),
    (
        ".pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
];

pub fn mime_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    if ext.is_empty() || !lower.contains('.') {
        return "application/octet-stream";
    }
    let dot_ext = format!(".{}", ext);
    MIME_MAP
        .iter()
        .find(|(k, _)| *k == dot_ext)
        .map(|(_, v)| *v)
        .unwrap_or("application/octet-stream")
}

pub fn is_previewable(mime: &str) -> bool {
    mime.starts_with("image/")
        || mime.starts_with("video/")
        || mime.starts_with("audio/")
        || mime == "text/plain"
        || mime == "text/markdown"
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DirEntryInfo {
    pub name: String,
    #[serde(rename = "isDir")]
    pub is_dir: bool,
    pub size: u64,
}

/// 目录扫描：返回 [{name, isDir, size}]，跳过隐藏文件，目录优先 + 名称排序。
/// 目录 size 恒为 0 —— 不递归计算子树大小（性能决策，见 HANDOVER）。
pub fn scan_dir(dir_path: &Path) -> std::io::Result<Vec<DirEntryInfo>> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(dir_path)?;
    for e in entries {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ft = e.file_type()?;
        let is_dir = ft.is_dir();
        let size = if ft.is_file() { e.metadata()?.len() } else { 0 };
        out.push(DirEntryInfo { name, is_dir, size });
    }
    out.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.cmp(&b.name),
    });
    Ok(out)
}

/// 收集文件与由内向外排列的目录，用于仅清理已扫描的空目录。
pub fn walk_files(dir: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut list = Vec::new();
    let mut dirs = Vec::new();
    walk_inner(dir, &mut list, &mut dirs)?;
    Ok((list, dirs))
}

fn walk_inner(dir: &Path, list: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        let metadata = std::fs::symlink_metadata(&p)?;
        if super::winutil::is_symlink_or_reparse(&metadata) {
            return Err(std::io::Error::other(format!(
                "下载目录包含链接或重解析点: {}",
                p.display()
            )));
        }
        if metadata.is_dir() {
            walk_inner(&p, list, dirs)?;
        } else if metadata.is_file() {
            list.push(p);
        }
    }
    dirs.push(dir.to_path_buf());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        format_iso, is_valid_filename, json_i64, json_text, json_u64, relative_suffix,
        replace_windows_reserved_chars, sanitize_filename,
    };
    use serde_json::json;
    use time::OffsetDateTime;

    #[test]
    fn preserves_utc_milliseconds_at_calendar_boundaries() {
        for (millis, expected) in [
            (0i128, "1970-01-01T00:00:00.000Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            (951_827_696_123, "2000-02-29T12:34:56.123Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
            (-2_203_891_200_000, "1900-03-01T00:00:00.000Z"),
        ] {
            let date =
                OffsetDateTime::from_unix_timestamp_nanos(millis * 1_000_000 + 456_789).unwrap();
            assert_eq!(format_iso(date), expected);
            assert_eq!(
                format_iso(date.to_offset(time::UtcOffset::from_hms(8, 0, 0).unwrap())),
                expected,
            );
        }
    }

    #[test]
    fn validates_and_sanitizes_filenames() {
        assert!(is_valid_filename("demo.txt"));
        assert!(!is_valid_filename(""));
        assert!(!is_valid_filename("."));
        assert!(!is_valid_filename(".."));
        assert!(!is_valid_filename("a/b"));
        assert!(!is_valid_filename("a:b"));
        assert!(!is_valid_filename(&"x".repeat(256)));
        assert_eq!(replace_windows_reserved_chars("a<b>c:d"), "a_b_c_d");
        assert_eq!(sanitize_filename(r"dir\bad:name?.txt . "), "bad_name_.txt");
        assert_eq!(sanitize_filename("..."), "");
    }

    #[test]
    fn extracts_json_scalars_and_relative_suffix() {
        let obj = json!({ "s": "abc", "n": 42, "neg": -5 });
        assert_eq!(json_text(&obj, "s"), "abc");
        assert_eq!(json_text(&obj, "n"), "42");
        assert_eq!(json_i64(Some(&obj["n"])), Some(42));
        assert_eq!(json_u64(Some(&obj["neg"])), Some(0));
        assert_eq!(
            relative_suffix(r"C:\Root", "c:/root/sub/a.txt"),
            Some("sub/a.txt".to_string())
        );
        assert_eq!(
            relative_suffix(r"C:\Root", r"c:\root\sub\a.txt"),
            Some(r"sub\a.txt".to_string())
        );
        assert_eq!(relative_suffix(r"C:\Root", r"C:\Root2\a.txt"), None);
        assert_eq!(
            relative_suffix("C:/İ", "c:/İ/file.txt"),
            Some("file.txt".to_string())
        );
    }

    #[test]
    fn directory_read_failures_are_not_empty_results() {
        let missing = std::env::temp_dir().join(format!(
            "folder-drive-missing-directory-{}-{}",
            std::process::id(),
            super::random_u64()
        ));
        assert!(super::scan_dir(&missing).is_err());
        assert!(super::walk_files(&missing).is_err());
    }
}
