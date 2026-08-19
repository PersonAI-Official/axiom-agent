//! 凭证加密（AES-256-GCM）
//!
//! 用于数据源凭证与服务器 SSH 凭证的统一加密存储。
//!
//! 设计见 `docs/服务器运维智能体设计文档/03-后端模块设计.md` §4.12：
//! - 主密钥（Master Key）：32 字节随机密钥，首次使用时生成，写入 `{data_dir}/secret.key`，
//!   **不落数据库**；文件权限尽量收紧（Unix `chmod 0600`；Windows 上 `chmod` 无效，
//!   需 ACL 收紧，TODO 可接 Windows ACL / Credential Manager，见 §6.2 可选增强）。
//! - 凭证密文格式：`v1:<nonce_b64>:<ciphertext_b64>`，写入 `credential_encrypted` / `credential` 字段。
//! - 密钥派生：文档建议 `HKDF(master_key, salt="axiom-credential-v1")`；当前未引入 hkdf
//!   依赖，**直接以主密钥作为 AES-256 密钥**（主密钥本身仅用于凭证加解密单一用途，
//!   与文档「避免与其它用途混用」的意图等价）；后续引入 hkdf 时需同步 bump 密文版本号。
//! - 密文格式：`v1:<nonce_b64>:<ciphertext_b64>`（两段均为 base64 标准编码；
//!   nonce 12 字节随机生成；GCM tag 由 aes-gcm crate 追加在密文尾部，不单独存储）。
//!
//! 主密钥一旦丢失，所有加密凭证不可恢复（见文档 §12 风险项）。

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use rand::RngCore;

/// 密文格式版本号（`v1` = 主密钥直用，未走 HKDF）
const VERSION: &str = "v1";
/// 主密钥文件名
const SECRET_KEY_FILE: &str = "secret.key";
/// 主密钥长度（AES-256）
const MASTER_KEY_LEN: usize = 32;
/// GCM nonce 长度（96 bit，aes-gcm 推荐值）
const NONCE_LEN: usize = 12;

/// 主密钥文件路径
pub fn master_key_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SECRET_KEY_FILE)
}

/// 主密钥是否已初始化
pub fn is_master_key_initialized(data_dir: &Path) -> bool {
    master_key_path(data_dir).is_file()
}

/// 确保主密钥存在：不存在则生成 32 字节随机密钥写入 `{data_dir}/secret.key`。
///
/// 已存在时直接返回（不覆盖）。Unix 上设置 0600 权限；Windows 上 chmod 无效，
/// 需通过 ACL 收紧（TODO，见文档 §6.2 / §12）。
pub fn ensure_master_key(data_dir: &Path) -> Result<(), String> {
    let path = master_key_path(data_dir);
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
    }
    let mut key = [0u8; MASTER_KEY_LEN];
    rand::thread_rng().fill_bytes(&mut key);
    std::fs::write(&path, key).map_err(|e| format!("写入主密钥文件失败: {e}"))?;
    // Windows 上该调用不生效（权限模型不同），需改用 ACL；此处仅对 Unix 生效
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 加密明文凭证，返回 `v1:<nonce_b64>:<ciphertext_b64>`。
///
/// 主密钥未初始化时自动初始化（首次使用数据库功能时生成）。
pub fn encrypt(data_dir: &Path, plaintext: &str) -> Result<String, String> {
    ensure_master_key(data_dir)?;
    let key = load_master_key(data_dir)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("加密器初始化失败: {e}"))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
        .map_err(|e| format!("凭证加密失败: {e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(format!(
        "{VERSION}:{}:{}",
        b64.encode(nonce_bytes),
        b64.encode(ciphertext)
    ))
}

/// 解密密文凭证。格式非法 / 版本不支持 / 密钥不匹配均返回 Err。
pub fn decrypt(data_dir: &Path, stored: &str) -> Result<String, String> {
    let mut parts = stored.splitn(3, ':');
    let version = parts.next().unwrap_or("");
    if version != VERSION {
        return Err(format!("不支持的凭证密文版本: {version}"));
    }
    let nonce_b64 = parts
        .next()
        .ok_or_else(|| "凭证密文格式非法（缺 nonce 段）".to_string())?;
    let ciphertext_b64 = parts
        .next()
        .ok_or_else(|| "凭证密文格式非法（缺密文段）".to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let nonce_bytes = b64
        .decode(nonce_b64)
        .map_err(|e| format!("nonce 解码失败: {e}"))?;
    if nonce_bytes.len() != NONCE_LEN {
        return Err(format!("nonce 长度非法: {} 字节", nonce_bytes.len()));
    }
    let ciphertext = b64
        .decode(ciphertext_b64)
        .map_err(|e| format!("密文解码失败: {e}"))?;
    let key = load_master_key(data_dir)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("解密器初始化失败: {e}"))?;
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_slice())
        .map_err(|_| "凭证解密失败（密钥不匹配或密文损坏）".to_string())?;
    String::from_utf8(plaintext).map_err(|e| format!("凭证明文非 UTF-8: {e}"))
}

/// 服务器凭证专用：加密后写入 `ops_server.credential`。
///
/// 与数据源凭证共用同一主密钥；密文以 `v1:` 前缀标识，便于与旧版明文数据区分。
pub fn encrypt_server_credential(data_dir: &Path, plaintext: &str) -> Result<String, String> {
    encrypt(data_dir, plaintext)
}

/// 服务器凭证专用：读取 `ops_server.credential` 并解密。
///
/// 向后兼容：若值不以 `v1:` 开头，视为旧版明文直接返回（建议迁移后删除此分支）。
pub fn decrypt_server_credential(data_dir: &Path, stored: &str) -> Result<String, String> {
    if stored.starts_with(&format!("{VERSION}:")) {
        decrypt(data_dir, stored)
    } else {
        // 旧版明文凭证：原样返回，由上层决定是否迁移为密文
        Ok(stored.to_string())
    }
}

/// 读取主密钥（每次加解密现读，避免在内存中长期持有副本）
fn load_master_key(data_dir: &Path) -> Result<Vec<u8>, String> {
    let path = master_key_path(data_dir);
    let key =
        std::fs::read(&path).map_err(|e| format!("读取主密钥失败 {}: {e}", path.display()))?;
    if key.len() != MASTER_KEY_LEN {
        return Err(format!("主密钥长度非法: {} 字节（期望 32）", key.len()));
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个独立的临时数据目录
    fn temp_data_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("axiom-cred-test-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip() {
        let dir = temp_data_dir("roundtrip");
        assert!(!is_master_key_initialized(&dir));
        let encrypted = encrypt(&dir, "s3cret-p@ssw0rd").unwrap();
        assert!(is_master_key_initialized(&dir));
        assert!(encrypted.starts_with("v1:"));
        // 密文不包含明文
        assert!(!encrypted.contains("s3cret"));
        // 同一明文两次加密结果不同（随机 nonce）
        let encrypted2 = encrypt(&dir, "s3cret-p@ssw0rd").unwrap();
        assert_ne!(encrypted, encrypted2);
        assert_eq!(decrypt(&dir, &encrypted).unwrap(), "s3cret-p@ssw0rd");
        assert_eq!(decrypt(&dir, &encrypted2).unwrap(), "s3cret-p@ssw0rd");
        // 空明文也可往返
        let empty = encrypt(&dir, "").unwrap();
        assert_eq!(decrypt(&dir, &empty).unwrap(), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_decrypt_with_wrong_key_fails() {
        let dir_a = temp_data_dir("a");
        let dir_b = temp_data_dir("b");
        let encrypted = encrypt(&dir_a, "password-of-a").unwrap();
        // dir_b 有自己的主密钥，解密 dir_a 的密文必须失败
        ensure_master_key(&dir_b).unwrap();
        assert!(decrypt(&dir_b, &encrypted).is_err());
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn test_decrypt_malformed_fails() {
        let dir = temp_data_dir("malformed");
        ensure_master_key(&dir).unwrap();
        assert!(decrypt(&dir, "").is_err());
        assert!(decrypt(&dir, "v9:aaaa:bbbb").is_err());
        assert!(decrypt(&dir, "v1:not-base64!!!:xxxx").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
