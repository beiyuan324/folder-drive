//! SQLite `settings` 表的唯一权威所有者：
//! 普通配置、存储目录、下载并发配置以及四家网盘加密凭据读写。

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use super::cloud;
use super::crypto::{decrypt_secret, encrypt_secret};
use super::error::{ApiError, ApiResult};
use super::models::DownloadConfigDto;
use super::util::now_iso;

pub const DEFAULT_UC_CONNECTIONS: i64 = 300;
pub const DEFAULT_HTTP_CONNECTIONS: i64 = 0;
pub const DEFAULT_MAX_RUNNING: i64 = 3;

const KEY_STORAGE_DIR: &str = "storage_dir";
const KEY_UC_CONNECTIONS: &str = "uc_connections";
const KEY_HTTP_CONNECTIONS: &str = "http_connections";
const KEY_MAX_RUNNING: &str = "max_running";
const KEY_UC_COOKIE: &str = "uc_cookie";

#[derive(Debug, Clone, Default)]
pub struct DownloadConfigPatch {
    pub uc_connections: Option<Value>,
    pub http_connections: Option<Value>,
    pub max_running: Option<Value>,
}

pub fn get(db: &Connection, key: &str, default: &str) -> ApiResult<String> {
    db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .map(|value| value.unwrap_or_else(|| default.to_string()))
    .map_err(ApiError::from_db)
}

pub fn get_i64(db: &Connection, key: &str, default: i64) -> ApiResult<i64> {
    Ok(get(db, key, "")?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v as i64)
        .unwrap_or(default))
}

pub fn set(db: &Connection, key: &str, value: &str) -> ApiResult<()> {
    db.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_iso()],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub fn set_in_tx(tx: &Transaction<'_>, key: &str, value: &str) -> ApiResult<()> {
    tx.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_iso()],
    )
    .map_err(ApiError::from_db)?;
    Ok(())
}

pub fn delete(db: &Connection, key: &str) -> ApiResult<()> {
    db.execute("DELETE FROM settings WHERE key = ?1", [key])
        .map_err(ApiError::from_db)?;
    Ok(())
}

pub fn get_storage_dir(db: &Connection) -> ApiResult<String> {
    get(db, KEY_STORAGE_DIR, "")
}

pub fn set_storage_dir_in_tx(tx: &Transaction<'_>, value: &str) -> ApiResult<()> {
    set_in_tx(tx, KEY_STORAGE_DIR, value)
}

pub fn get_download_config(db: &Connection) -> ApiResult<DownloadConfigDto> {
    Ok(DownloadConfigDto {
        uc_connections: get_i64(db, KEY_UC_CONNECTIONS, DEFAULT_UC_CONNECTIONS)?,
        http_connections: get_i64(db, KEY_HTTP_CONNECTIONS, DEFAULT_HTTP_CONNECTIONS)?,
        max_running: get_i64(db, KEY_MAX_RUNNING, DEFAULT_MAX_RUNNING)?,
    })
}

pub fn save_download_config(
    db: &Connection,
    patch: &DownloadConfigPatch,
) -> ApiResult<DownloadConfigDto> {
    let values = [
        (KEY_UC_CONNECTIONS, patch.uc_connections.clone(), 1, 1000),
        (
            KEY_HTTP_CONNECTIONS,
            patch.http_connections.clone(),
            0,
            1000,
        ),
        (KEY_MAX_RUNNING, patch.max_running.clone(), 1, 10),
    ];
    let tx = db.unchecked_transaction().map_err(ApiError::from_db)?;
    for (key, value, min, max) in values {
        if let Some(value) = value {
            set_in_tx(&tx, key, &clamp_number(value, min, max)?.to_string())?;
        }
    }
    let result = get_download_config(&tx)?;
    tx.commit().map_err(ApiError::from_db)?;
    Ok(result)
}

fn clamp_number(value: Value, min: i64, max: i64) -> ApiResult<i64> {
    let n = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse::<f64>().ok(),
        Value::Bool(v) => Some(if v { 1.0 } else { 0.0 }),
        Value::Null => Some(0.0),
        _ => None,
    }
    .filter(|v| v.is_finite())
    .ok_or_else(|| ApiError::internal("参数必须是数字"))?;
    Ok((n.round() as i64).clamp(min, max))
}

// ---------- UC Cookie 读写（加密存储） ----------

pub fn get_uc_cookie(db: &Connection, data_dir: &Path) -> ApiResult<String> {
    let enc = get(db, KEY_UC_COOKIE, "")?;
    if enc.is_empty() {
        Ok(String::new())
    } else {
        decrypt_secret(data_dir, &enc)
    }
}

fn encrypt_credential(db: &Connection, data_dir: &Path, plain: &str) -> ApiResult<String> {
    if !super::config::Paths::new(data_dir).secret_file.exists() {
        let stored: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key IN ('uc_cookie', 'cloud_quark', 'cloud_baidu', 'cloud_xunlei') AND value != '')",
                [],
                |row| row.get(0),
            )
            .map_err(ApiError::from_db)?;
        if stored {
            return Err(ApiError::internal("凭据密钥缺失，请恢复原密钥后再保存"));
        }
    }
    encrypt_secret(data_dir, plain)
}

pub fn save_uc_cookie(db: &Connection, data_dir: &Path, cookie: &str) -> ApiResult<()> {
    set(
        db,
        KEY_UC_COOKIE,
        &encrypt_credential(db, data_dir, cookie.trim())?,
    )
}

pub fn clear_uc_cookie(db: &Connection) -> ApiResult<()> {
    delete(db, KEY_UC_COOKIE)
}

pub fn has_uc_cookie(db: &Connection, data_dir: &Path) -> ApiResult<bool> {
    Ok(!get_uc_cookie(db, data_dir)?.is_empty())
}

// ---------- 夸克 / 百度 / 迅雷 凭据读写（加密存储） ----------

pub fn get_cloud_credential(db: &Connection, data_dir: &Path, platform: &str) -> ApiResult<Value> {
    cloud::platform_name(platform)?;
    let encrypted = get(db, &format!("cloud_{platform}"), "")?;
    if encrypted.is_empty() {
        return Ok(json!({}));
    }
    let plain = decrypt_secret(data_dir, &encrypted)?;
    serde_json::from_str(&plain).map_err(|_| ApiError::internal("网盘凭据读取失败，请重新保存"))
}

pub fn cloud_credential_configured(
    db: &Connection,
    data_dir: &Path,
    platform: &str,
) -> ApiResult<bool> {
    let credential = get_cloud_credential(db, data_dir, platform)?;
    Ok(credential.as_object().is_some_and(|o| {
        o.values()
            .any(|v| v.as_str().is_some_and(|s| !s.is_empty()))
    }))
}

pub fn save_cloud_credential(
    db: &Connection,
    data_dir: &Path,
    platform: &str,
    body: &Value,
) -> ApiResult<()> {
    cloud::platform_name(platform)?;
    let fields: &[&str] = if platform == "xunlei" {
        &[
            "cookie",
            "authorization",
            "captchaToken",
            "deviceId",
            "clientVersion",
        ]
    } else {
        &["cookie"]
    };
    let mut credential = get_cloud_credential(db, data_dir, platform)?;
    for key in fields {
        if let Some(value) = body.get(*key) {
            let value = value
                .as_str()
                .ok_or_else(|| ApiError::bad_request("凭据必须为文本"))?
                .trim();
            if value.contains(['\r', '\n']) {
                return Err(ApiError::bad_request("请粘贴单个请求头的值，不能包含换行"));
            }
            if !value.is_empty() {
                credential[*key] = json!(value);
            }
        }
    }
    if credential.as_object().is_none_or(|o| o.is_empty()) {
        return Err(ApiError::bad_request("请输入凭据"));
    }
    set(
        db,
        &format!("cloud_{platform}"),
        &encrypt_credential(db, data_dir, &credential.to_string())?,
    )
}

pub fn clear_cloud_credential(db: &Connection, platform: &str) -> ApiResult<()> {
    cloud::platform_name(platform)?;
    delete(db, &format!("cloud_{platform}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::db::open_db;
    use crate::backend::util::random_u64;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "folder-drive-settings-{tag}-{}-{}",
            std::process::id(),
            random_u64()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn download_config_defaults_and_clamps() {
        let dir = temp_dir("cfg");
        let conn = open_db(&dir.join("test.db")).unwrap();
        assert_eq!(
            get_download_config(&conn).unwrap(),
            DownloadConfigDto {
                uc_connections: 300,
                http_connections: 0,
                max_running: 3,
            }
        );
        let updated = save_download_config(
            &conn,
            &DownloadConfigPatch {
                uc_connections: Some(json!(5000)),
                http_connections: Some(json!(-3)),
                max_running: Some(json!("20")),
            },
        )
        .unwrap();
        assert_eq!(
            updated,
            DownloadConfigDto {
                uc_connections: 1000,
                http_connections: 0,
                max_running: 10,
            }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn credentials_encrypt_and_reject_newlines() {
        let dir = temp_dir("cred");
        let conn = open_db(&dir.join("test.db")).unwrap();
        assert!(!has_uc_cookie(&conn, &dir).unwrap());
        save_uc_cookie(&conn, &dir, "  ctoken=abc; session=1  ").unwrap();
        assert!(has_uc_cookie(&conn, &dir).unwrap());
        assert_eq!(get_uc_cookie(&conn, &dir).unwrap(), "ctoken=abc; session=1");
        clear_uc_cookie(&conn).unwrap();
        assert!(!has_uc_cookie(&conn, &dir).unwrap());

        assert!(!cloud_credential_configured(&conn, &dir, "quark").unwrap());
        save_cloud_credential(&conn, &dir, "quark", &json!({ "cookie": "k=v" })).unwrap();
        assert!(cloud_credential_configured(&conn, &dir, "quark").unwrap());
        assert_eq!(
            get_cloud_credential(&conn, &dir, "quark").unwrap(),
            json!({ "cookie": "k=v" })
        );
        assert!(
            save_cloud_credential(&conn, &dir, "quark", &json!({ "cookie": "bad\nline" })).is_err()
        );
        clear_cloud_credential(&conn, "quark").unwrap();
        assert!(!cloud_credential_configured(&conn, &dir, "quark").unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }
}
