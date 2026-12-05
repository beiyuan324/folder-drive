//! AES-256-GCM 凭据加密原语。
//! 密钥：%APPDATA%/folder-drive/.secret（首次随机 32 字节生成，随用户数据走，卸载即失）。
//! 密文格式：`v1:{iv_b64}:{tag_b64}:{data_b64}`（与既有格式完全兼容，可互相解密）。

use std::io::{ErrorKind, Write};
use std::path::Path;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine;
use rand_core::{OsRng, RngCore};

use super::config::Paths;
use super::error::{ApiError, ApiResult};

fn load_key(data_dir: &Path, create: bool) -> ApiResult<[u8; 32]> {
    let path = Paths::new(data_dir).secret_file;
    match std::fs::read(&path) {
        Ok(bytes) => bytes
            .try_into()
            .map_err(|_| ApiError::internal("凭据密钥文件损坏，请恢复原密钥")),
        Err(err) if err.kind() == ErrorKind::NotFound && create => {
            let mut key = [0u8; 32];
            OsRng.fill_bytes(&mut key);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|err| ApiError::internal(format!("创建凭据密钥失败: {err}")))?;
            file.write_all(&key)
                .and_then(|_| file.sync_all())
                .map_err(|err| ApiError::internal(format!("保存凭据密钥失败: {err}")))?;
            Ok(key)
        }
        Err(err) => Err(ApiError::internal(format!("读取凭据密钥失败: {err}"))),
    }
}

fn b64_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn b64_decode(s: &str) -> Result<Vec<u8>, ()> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|_| ())
}

/// AES-256-GCM 加密，输出 `v1:iv:tag:data` 格式。
pub fn encrypt_secret(data_dir: &Path, plain: &str) -> ApiResult<String> {
    let key = load_key(data_dir, true)?;
    let cipher = Aes256Gcm::new_from_slice(&key).expect("AES-256 密钥长度固定为 32 字节");
    let mut iv = [0u8; 12];
    OsRng.fill_bytes(&mut iv);
    match cipher.encrypt(Nonce::from_slice(&iv), plain.as_bytes()) {
        // aes-gcm crate 输出 ciphertext||tag（tag 固定 16 字节，在末尾）
        Ok(mut ct) => {
            let tag = ct.split_off(ct.len() - 16);
            Ok(format!(
                "v1:{}:{}:{}",
                b64_encode(&iv),
                b64_encode(&tag),
                b64_encode(&ct)
            ))
        }
        Err(_) => Err(ApiError::internal("凭据加密失败")),
    }
}

/// 解密时只读取已有密钥，避免密钥丢失时覆盖仍可恢复的凭据。
pub fn decrypt_secret(data_dir: &Path, payload: &str) -> ApiResult<String> {
    let parts: Vec<&str> = payload.split(':').collect();
    if parts.len() != 4 || parts[0] != "v1" {
        return Err(ApiError::internal("凭据格式损坏，请重新保存"));
    }
    let (Ok(iv), Ok(tag), Ok(data)) = (
        b64_decode(parts[1]),
        b64_decode(parts[2]),
        b64_decode(parts[3]),
    ) else {
        return Err(ApiError::internal("凭据格式损坏，请重新保存"));
    };
    if iv.len() != 12 || tag.len() != 16 {
        return Err(ApiError::internal("凭据格式损坏，请重新保存"));
    }
    let key = load_key(data_dir, false)?;
    let cipher = Aes256Gcm::new_from_slice(&key).expect("AES-256 密钥长度固定为 32 字节");
    let mut ct_and_tag = data;
    ct_and_tag.extend_from_slice(&tag);
    match cipher.decrypt(Nonce::from_slice(&iv), ct_and_tag.as_ref()) {
        Ok(plain) => {
            String::from_utf8(plain).map_err(|_| ApiError::internal("凭据内容损坏，请重新保存"))
        }
        Err(_) => Err(ApiError::internal("凭据解密失败，请恢复原密钥或重新保存")),
    }
}
