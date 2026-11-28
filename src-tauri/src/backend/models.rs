//! HTTP DTO（与前端 types/index.ts 契约一一对应）。

use serde::Serialize;
use serde_json::Value;

use super::error::{ApiError, ApiResult};

#[derive(Debug, Clone, Serialize)]
pub struct FileDto {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub is_dir: bool,
    pub path: String,
    pub size: i64,
    pub mime: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskDto {
    pub id: i64,
    pub gopeed_id: String,
    pub source: String,
    pub source_url: String,
    pub status: String,
    pub progress: f64,
    pub speed: i64,
    pub error: String,
    pub target_dir: String,
    pub metadata: Value,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub children: Vec<TreeNode>,
}

/// UC 分享内文件条目（对应前端 UcFile）
#[derive(Debug, Clone, Serialize)]
pub struct UcFileDto {
    pub fid: String,
    pub name: String,
    pub size: i64,
    pub file: bool,
    pub format_type: String,
    pub share_fid_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadConfigDto {
    pub uc_connections: i64,
    pub http_connections: i64,
    pub max_running: i64,
}

/// 请求体或查询参数中的 parent 引用：
/// Root = null / 'root' / 缺失；Id(n) = 数字；Invalid = 其他。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParentRef {
    Root,
    Id(i64),
    Invalid,
}

impl ParentRef {
    /// 解析 JSON 请求体中的 parent 字段。
    pub fn parse_json(v: Option<&Value>) -> Self {
        match v {
            None | Some(Value::Null) => ParentRef::Root,
            Some(Value::String(s)) => Self::parse_str(Some(s)),
            Some(Value::Number(n)) => n.as_i64().map(ParentRef::Id).unwrap_or(ParentRef::Invalid),
            Some(_) => ParentRef::Invalid,
        }
    }

    /// 解析查询参数或表单字符串形式的 parent。
    pub fn parse_str(raw: Option<&str>) -> Self {
        match raw {
            None => ParentRef::Root,
            Some(s) if s.trim() == "root" => ParentRef::Root,
            Some(s) => s
                .trim()
                .parse::<i64>()
                .map(ParentRef::Id)
                .unwrap_or(ParentRef::Invalid),
        }
    }

    pub fn as_option(&self) -> ApiResult<Option<i64>> {
        match self {
            ParentRef::Root => Ok(None),
            ParentRef::Id(id) => Ok(Some(*id)),
            ParentRef::Invalid => Err(ApiError::not_found("目录不存在")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DownloadConfigDto, ParentRef};
    use serde_json::json;

    #[test]
    fn download_config_serializes_as_camel_case() {
        let dto = DownloadConfigDto {
            uc_connections: 300,
            http_connections: 16,
            max_running: 3,
        };
        assert_eq!(
            serde_json::to_value(dto).unwrap(),
            json!({
                "ucConnections": 300,
                "httpConnections": 16,
                "maxRunning": 3
            })
        );
    }

    #[test]
    fn parent_ref_parses_json_and_str_uniformly() {
        assert_eq!(ParentRef::parse_json(None), ParentRef::Root);
        assert_eq!(ParentRef::parse_json(Some(&json!(null))), ParentRef::Root);
        assert_eq!(ParentRef::parse_json(Some(&json!("root"))), ParentRef::Root);
        assert_eq!(
            ParentRef::parse_json(Some(&json!(" 42 "))),
            ParentRef::Id(42)
        );
        assert_eq!(ParentRef::parse_json(Some(&json!(7))), ParentRef::Id(7));
        assert_eq!(
            ParentRef::parse_json(Some(&json!("abc"))),
            ParentRef::Invalid
        );
        assert_eq!(ParentRef::parse_str(None), ParentRef::Root);
        assert_eq!(ParentRef::parse_str(Some("root")), ParentRef::Root);
        assert_eq!(ParentRef::parse_str(Some("99")), ParentRef::Id(99));
        assert_eq!(ParentRef::parse_str(Some("bad")), ParentRef::Invalid);
    }
}
