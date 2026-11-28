//! AES-256-GCM 凭据加密原语。
//! 密钥：%APPDATA%/folder-drive/.secret（首次随机 32 字节生成，随用户数据走，卸载即失）。
//! 密文格式：`v1:{iv_b64}:{tag_b64}:{data_b64}`（与既有格式完全兼容，可互相解密）。

use std::path::Path;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine;
use rand_core::{OsRng, RngCore};

use super::config::Paths;

fn load_key(data_dir: &Path) -> [u8; 32] {
    let path = Paths::new(data_dir).secret_file;
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return key;
        }
    }
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    let _ = std::fs::write(&path, key);
    key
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
pub fn encrypt_secret(data_dir: &Path, plain: &str) -> String {
    let key = load_key(data_dir);
    let Ok(cipher) = Aes256Gcm::new_from_slice(&key) else {
        return String::new();
    };
    let mut iv = [0u8; 12];
    OsRng.fill_bytes(&mut iv);
    match cipher.encrypt(Nonce::from_slice(&iv), plain.as_bytes()) {
        // aes-gcm crate 输出 ciphertext||tag（tag 固定 16 字节，在末尾）
        Ok(mut ct) => {
            if ct.len() < 16 {
                return String::new();
            }
            let tag = ct.split_off(ct.len() - 16);
            format!(
                "v1:{}:{}:{}",
                b64_encode(&iv),
                b64_encode(&tag),
                b64_encode(&ct)
            )
        }
        Err(_) => String::new(),
    }
}

/// 解密（格式错误/密钥不符/密文损坏 → 空串）。
pub fn decrypt_secret(data_dir: &Path, payload: &str) -> String {
    let parts: Vec<&str> = payload.split(':').collect();
    if parts.len() != 4 || parts[0] != "v1" {
        return String::new();
    }
    let (Ok(iv), Ok(tag), Ok(data)) = (
        b64_decode(parts[1]),
        b64_decode(parts[2]),
        b64_decode(parts[3]),
    ) else {
        return String::new();
    };
    if iv.len() != 12 || tag.len() != 16 {
        return String::new();
    }
    let key = load_key(data_dir);
    let Ok(cipher) = Aes256Gcm::new_from_slice(&key) else {
        return String::new();
    };
    let mut ct_and_tag = data;
    ct_and_tag.extend_from_slice(&tag);
    match cipher.decrypt(Nonce::from_slice(&iv), ct_and_tag.as_ref()) {
        Ok(plain) => String::from_utf8_lossy(&plain).to_string(),
        Err(_) => String::new(),
    }
}
