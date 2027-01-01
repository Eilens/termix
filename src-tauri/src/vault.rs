//! 本地凭据静态加密模块（Argon2id + AES-256-GCM，纯 Rust 零原生依赖）。
//!
//! - 默认关闭以兼容旧版免密数据库；用户可在「设置 → 安全与凭据加密」中按需开启。
//! - 密文信封格式：`enc:v1:<base64(12B nonce || ciphertext || 16B tag)>`。
//! - 启用/修改主密码/关闭时，在单个 SQLite 事务内原子迁移 `secrets` 与 `keychain` 表。
//! - 主密钥仅驻留内存，并使用 `Zeroizing<[u8; 32]>` 在锁定时自动清零。

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::sync::Mutex;
use zeroize::Zeroizing;

pub const ENC_PREFIX: &str = "enc:v1:";
const META_ENABLED: &str = "vault_enabled";
const META_SALT: &str = "vault_salt";
const META_CHECK: &str = "vault_check";
const SENTINEL_PLAINTEXT: &str = "TERMIX_VAULT_OK_V1";
const NONCE_LEN: usize = 12;
const SALT_LEN: usize = 16;

#[derive(Debug, Clone, Serialize)]
pub struct VaultStatus {
    pub enabled: bool,
    pub unlocked: bool,
}

/// 内存中持有派生后的 256-bit 主密钥；锁定或进程退出时自动 zeroize 清零。
pub struct VaultState(pub Mutex<Option<Zeroizing<[u8; 32]>>>);

impl Default for VaultState {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl VaultState {
    pub fn set_key(&self, key: Zeroizing<[u8; 32]>) {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(key);
    }

    pub fn clear(&self) {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    pub fn key_copy(&self) -> Option<Zeroizing<[u8; 32]>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|k| Zeroizing::new(**k))
    }

    pub fn is_unlocked(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

pub fn is_encrypted(value: &str) -> bool {
    value.starts_with(ENC_PREFIX)
}

pub fn is_enabled(conn: &Connection) -> bool {
    get_meta(conn, META_ENABLED).as_deref() == Some("true")
}

pub fn status(conn: &Connection, state: &VaultState) -> VaultStatus {
    let enabled = is_enabled(conn);
    VaultStatus {
        enabled,
        unlocked: !enabled || state.is_unlocked(),
    }
}

fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("保存加密元数据失败: {e}"))?;
    Ok(())
}

fn del_meta(conn: &Connection, key: &str) -> Result<(), String> {
    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
        .map_err(|e| format!("删除加密元数据失败: {e}"))?;
    Ok(())
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| format!("生成安全随机数失败: {e}"))?;
    Ok(buf)
}

/// 使用 Argon2id（19 MiB, t=2, p=1）从主密码与盐值派生 256-bit 密钥。
pub fn derive_key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    let params = Params::new(19 * 1024, 2, 1, Some(32))
        .map_err(|e| format!("Argon2id 参数无效: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|e| format!("主密码派生密钥失败: {e}"))?;
    Ok(key)
}

pub fn encrypt_str(key: &[u8; 32], plaintext: &str) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| format!("初始化 AES-256-GCM 失败: {e}"))?;
    let nonce_bytes = random_bytes::<NONCE_LEN>()?;
    let nonce = Nonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext.as_bytes())
        .map_err(|_| "加密凭据失败".to_string())?;
    let mut blob = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&ciphertext);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&blob);
    Ok(format!("{ENC_PREFIX}{b64}"))
}

pub fn decrypt_str(key: &[u8; 32], stored: &str) -> Result<String, String> {
    let Some(b64) = stored.strip_prefix(ENC_PREFIX) else {
        // 兼容未加密的旧记录
        return Ok(stored.to_string());
    };
    let blob = base64::engine::general_purpose::STANDARD
        .decode(b64.as_bytes())
        .map_err(|_| "凭据密文格式损坏（base64 解码失败）".to_string())?;
    if blob.len() < NONCE_LEN + 16 {
        return Err("凭据密文长度非法".to_string());
    }
    let (nonce_slice, ct) = blob.split_at(NONCE_LEN);
    let mut nonce_arr = [0u8; NONCE_LEN];
    nonce_arr.copy_from_slice(nonce_slice);
    let nonce = Nonce::from(nonce_arr);
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| format!("初始化 AES-256-GCM 失败: {e}"))?;
    let plain = cipher
        .decrypt(&nonce, ct)
        .map_err(|_| "解密失败：主密码错误或数据已损坏".to_string())?;
    String::from_utf8(plain).map_err(|_| "解密结果不是有效的 UTF-8 文本".to_string())
}

/// 使用独立密码（Argon2id + AES-256-GCM）加密任意字节数据，返回 `(salt, nonce, ciphertext)`。
pub fn encrypt_bytes_with_password(
    password: &str,
    plaintext: &[u8],
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    if password.chars().count() < 6 {
        return Err("备份加密密码至少需要 6 个字符".to_string());
    }
    let salt = random_bytes::<SALT_LEN>()?;
    let nonce_bytes = random_bytes::<NONCE_LEN>()?;
    let key = derive_key(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|e| format!("初始化 AES-256-GCM 失败: {e}"))?;
    let nonce = Nonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext)
        .map_err(|_| "加密备份数据失败".to_string())?;
    Ok((salt.to_vec(), nonce_bytes.to_vec(), ciphertext))
}

/// 使用独立密码解密 Argon2id + AES-256-GCM 密文，返回自动清零的明文缓冲。
pub fn decrypt_bytes_with_password(
    password: &str,
    salt: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    if password.is_empty() {
        return Err("请输入备份解密密码".to_string());
    }
    if salt.len() != SALT_LEN {
        return Err("备份盐值长度非法".to_string());
    }
    if nonce.len() != NONCE_LEN {
        return Err("备份 nonce 长度非法".to_string());
    }
    if ciphertext.len() < 16 {
        return Err("备份密文长度非法".to_string());
    }
    let key = derive_key(password, salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref())
        .map_err(|e| format!("初始化 AES-256-GCM 失败: {e}"))?;
    let mut nonce_arr = [0u8; NONCE_LEN];
    nonce_arr.copy_from_slice(nonce);
    let plain = cipher
        .decrypt(&Nonce::from(nonce_arr), ciphertext)
        .map_err(|_| "解密失败：备份密码错误或文件已损坏".to_string())?;
    Ok(Zeroizing::new(plain))
}

fn verify_password_with_db(conn: &Connection, password: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    if !is_enabled(conn) {
        return Err("尚未启用主密码加密".to_string());
    }
    let salt_b64 = get_meta(conn, META_SALT).ok_or_else(|| "缺少加密盐值元数据".to_string())?;
    let check_enc = get_meta(conn, META_CHECK).ok_or_else(|| "缺少加密校验元数据".to_string())?;
    let salt = base64::engine::general_purpose::STANDARD
        .decode(salt_b64.as_bytes())
        .map_err(|_| "加密盐值损坏".to_string())?;
    let key = derive_key(password, &salt)?;
    let check = decrypt_str(&key, &check_enc).map_err(|_| "主密码错误".to_string())?;
    if check != SENTINEL_PLAINTEXT {
        return Err("主密码错误".to_string());
    }
    Ok(key)
}

fn collect_secrets(conn: &Connection) -> Result<Vec<(i64, String)>, String> {
    let mut stmt = conn
        .prepare("SELECT host_id, secret FROM secrets")
        .map_err(|e| format!("读取 secrets 表失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("查询 secrets 表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 secrets 行失败: {e}"))
}

fn collect_keychain_secrets(conn: &Connection) -> Result<Vec<(i64, String)>, String> {
    let mut stmt = conn
        .prepare("SELECT id, secret FROM keychain WHERE secret IS NOT NULL AND secret != ''")
        .map_err(|e| format!("读取 keychain 表失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("查询 keychain 表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 keychain 行失败: {e}"))
}

/// 若已启用加密，则用内存密钥加密；未启用则原样返回。
pub fn maybe_encrypt(conn: &Connection, state: &VaultState, plaintext: &str) -> Result<String, String> {
    if !is_enabled(conn) || plaintext.is_empty() {
        return Ok(plaintext.to_string());
    }
    let key = state
        .key_copy()
        .ok_or_else(|| "凭据库已锁定，请先输入主密码解锁".to_string())?;
    encrypt_str(&key, plaintext)
}

/// 若密文带 `enc:v1:` 前缀，则用内存密钥解密；否则原样返回。
pub fn maybe_decrypt(state: &VaultState, stored: &str) -> Result<String, String> {
    if !is_encrypted(stored) {
        return Ok(stored.to_string());
    }
    let key = state
        .key_copy()
        .ok_or_else(|| "凭据库已锁定，请先输入主密码解锁".to_string())?;
    decrypt_str(&key, stored)
}

/// 开启主密码加密：原子加密所有现存 `secrets` 和 `keychain` 凭据，并立即解锁。
pub fn enable(conn: &mut Connection, state: &VaultState, password: &str) -> Result<(), String> {
    if is_enabled(conn) {
        return Err("已启用主密码加密".to_string());
    }
    if password.chars().count() < 6 {
        return Err("主密码长度至少需要 6 位".to_string());
    }
    let salt = random_bytes::<SALT_LEN>()?;
    let key = derive_key(password, &salt)?;
    let salt_b64 = base64::engine::general_purpose::STANDARD.encode(salt);
    let check_enc = encrypt_str(&key, SENTINEL_PLAINTEXT)?;

    let secrets = collect_secrets(conn)?;
    let kc_secrets = collect_keychain_secrets(conn)?;

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启加密事务失败: {e}"))?;
    for (host_id, val) in secrets {
        if !val.is_empty() && !is_encrypted(&val) {
            let enc = encrypt_str(&key, &val)?;
            tx.execute(
                "UPDATE secrets SET secret = ?1 WHERE host_id = ?2",
                params![enc, host_id],
            )
            .map_err(|e| format!("加密主机凭据失败: {e}"))?;
        }
    }
    for (id, val) in kc_secrets {
        if !val.is_empty() && !is_encrypted(&val) {
            let enc = encrypt_str(&key, &val)?;
            tx.execute(
                "UPDATE keychain SET secret = ?1 WHERE id = ?2",
                params![enc, id],
            )
            .map_err(|e| format!("加密 Keychain 凭据失败: {e}"))?;
        }
    }
    set_meta(&tx, META_SALT, &salt_b64)?;
    set_meta(&tx, META_CHECK, &check_enc)?;
    set_meta(&tx, META_ENABLED, "true")?;
    tx.commit().map_err(|e| format!("提交加密事务失败: {e}"))?;

    state.set_key(key);
    Ok(())
}

/// 校验主密码并将派生密钥载入内存（解锁会话）。
pub fn unlock(conn: &Connection, state: &VaultState, password: &str) -> Result<(), String> {
    let key = verify_password_with_db(conn, password)?;
    state.set_key(key);
    Ok(())
}

/// 锁定会话并立即 zeroize 清零内存密钥。
pub fn lock(state: &VaultState) {
    state.clear();
}

/// 修改主密码：原子重加密所有现存凭据并更换随机盐值。
pub fn change_password(
    conn: &mut Connection,
    state: &VaultState,
    current_password: &str,
    new_password: &str,
) -> Result<(), String> {
    if new_password.chars().count() < 6 {
        return Err("新主密码长度至少需要 6 位".to_string());
    }
    let old_key = verify_password_with_db(conn, current_password)?;
    let new_salt = random_bytes::<SALT_LEN>()?;
    let new_key = derive_key(new_password, &new_salt)?;
    let new_salt_b64 = base64::engine::general_purpose::STANDARD.encode(new_salt);
    let new_check_enc = encrypt_str(&new_key, SENTINEL_PLAINTEXT)?;

    let secrets = collect_secrets(conn)?;
    let kc_secrets = collect_keychain_secrets(conn)?;

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启重加密事务失败: {e}"))?;
    for (host_id, val) in secrets {
        if val.is_empty() {
            continue;
        }
        let plain = Zeroizing::new(decrypt_str(&old_key, &val)?);
        let re_enc = encrypt_str(&new_key, &plain)?;
        tx.execute(
            "UPDATE secrets SET secret = ?1 WHERE host_id = ?2",
            params![re_enc, host_id],
        )
        .map_err(|e| format!("重加密主机凭据失败: {e}"))?;
    }
    for (id, val) in kc_secrets {
        if val.is_empty() {
            continue;
        }
        let plain = Zeroizing::new(decrypt_str(&old_key, &val)?);
        let re_enc = encrypt_str(&new_key, &plain)?;
        tx.execute(
            "UPDATE keychain SET secret = ?1 WHERE id = ?2",
            params![re_enc, id],
        )
        .map_err(|e| format!("重加密 Keychain 凭据失败: {e}"))?;
    }
    set_meta(&tx, META_SALT, &new_salt_b64)?;
    set_meta(&tx, META_CHECK, &new_check_enc)?;
    tx.commit().map_err(|e| format!("提交重加密事务失败: {e}"))?;

    state.set_key(new_key);
    Ok(())
}

/// 关闭主密码加密：原子解密所有凭据回明文，并清除加密元数据。
pub fn disable(conn: &mut Connection, state: &VaultState, current_password: &str) -> Result<(), String> {
    let old_key = verify_password_with_db(conn, current_password)?;
    let secrets = collect_secrets(conn)?;
    let kc_secrets = collect_keychain_secrets(conn)?;

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启解密迁移事务失败: {e}"))?;
    for (host_id, val) in secrets {
        if is_encrypted(&val) {
            let plain = Zeroizing::new(decrypt_str(&old_key, &val)?);
            tx.execute(
                "UPDATE secrets SET secret = ?1 WHERE host_id = ?2",
                params![plain.as_str(), host_id],
            )
            .map_err(|e| format!("解密主机凭据失败: {e}"))?;
        }
    }
    for (id, val) in kc_secrets {
        if is_encrypted(&val) {
            let plain = Zeroizing::new(decrypt_str(&old_key, &val)?);
            tx.execute(
                "UPDATE keychain SET secret = ?1 WHERE id = ?2",
                params![plain.as_str(), id],
            )
            .map_err(|e| format!("解密 Keychain 凭据失败: {e}"))?;
        }
    }
    del_meta(&tx, META_ENABLED)?;
    del_meta(&tx, META_SALT)?;
    del_meta(&tx, META_CHECK)?;
    tx.commit().map_err(|e| format!("提交解密迁移事务失败: {e}"))?;

    state.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_full_lifecycle_encrypts_rotates_and_disables() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE secrets (host_id INTEGER PRIMARY KEY, secret TEXT NOT NULL);
             CREATE TABLE keychain (id INTEGER PRIMARY KEY AUTOINCREMENT, secret TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO secrets (host_id, secret) VALUES (1, 'host-pw-1')", []).unwrap();
        conn.execute("INSERT INTO keychain (secret) VALUES ('kc-pw-1')", []).unwrap();

        let state = VaultState::default();
        assert!(!status(&conn, &state).enabled);
        assert!(status(&conn, &state).unlocked);

        // Enable
        enable(&mut conn, &state, "master-123").unwrap();
        assert!(status(&conn, &state).enabled);
        assert!(status(&conn, &state).unlocked);

        let raw_s: String = conn.query_row("SELECT secret FROM secrets WHERE host_id = 1", [], |r| r.get(0)).unwrap();
        assert!(raw_s.starts_with(ENC_PREFIX), "expected ciphertext, got {raw_s}");
        assert!(!raw_s.contains("host-pw-1"));
        assert_eq!(maybe_decrypt(&state, &raw_s).unwrap(), "host-pw-1");

        // Lock blocks decrypt
        lock(&state);
        assert!(!status(&conn, &state).unlocked);
        assert!(maybe_decrypt(&state, &raw_s).is_err());

        // Wrong password rejected
        assert!(unlock(&conn, &state, "wrong-pw").is_err());

        // Correct password unlocks
        unlock(&conn, &state, "master-123").unwrap();
        assert_eq!(maybe_decrypt(&state, &raw_s).unwrap(), "host-pw-1");

        // Rotate password
        change_password(&mut conn, &state, "master-123", "new-master-456").unwrap();
        let raw_s2: String = conn.query_row("SELECT secret FROM secrets WHERE host_id = 1", [], |r| r.get(0)).unwrap();
        assert!(raw_s2.starts_with(ENC_PREFIX));
        assert_ne!(raw_s, raw_s2);
        assert_eq!(maybe_decrypt(&state, &raw_s2).unwrap(), "host-pw-1");

        // Old password no longer works
        lock(&state);
        assert!(unlock(&conn, &state, "master-123").is_err());
        unlock(&conn, &state, "new-master-456").unwrap();

        // Disable restores plaintext cleanly
        disable(&mut conn, &state, "new-master-456").unwrap();
        assert!(!status(&conn, &state).enabled);
        let plain_s: String = conn.query_row("SELECT secret FROM secrets WHERE host_id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(plain_s, "host-pw-1");
        let plain_k: String = conn.query_row("SELECT secret FROM keychain WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(plain_k, "kc-pw-1");
    }
}
