//! 高级功能模块：
//! - ProxyJump 链式跳板机连接（递归解析 `jump_host_id`，防环路 + 深度上限 5）
//! - 真正的 `russh-sftp 4.0` 文件浏览、预览、建目录、重命名、删除、上传、下载
//! - 轻量 Linux `/proc` 实时服务器监控采样解析
//! - 主机簿 / 分组 / Snippets JSON 导入导出备份

use crate::db;
use crate::ssh::{Auth, ClientHandler, ProgressCb, SharedDb, SshSession};
use crate::vault;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use russh::client::Handle;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub type SftpProgressCb = Arc<dyn Fn(u64, u64) + Send + Sync>;

const MAX_JUMP_DEPTH: usize = 5;
const MAX_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_SFTP_EDIT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB 远程文本编辑上限
const MAX_SFTP_UPLOAD_BYTES: usize = 64 * 1024 * 1024; // 64 MiB

/// 从数据库加载主机的连接记录与解密后的认证信息。
pub fn load_host_auth(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
) -> Result<(db::HostRecord, Auth), String> {
    let (record, raw_secret) = {
        let conn = db.lock().map_err(|_| "数据库被锁定".to_string())?;
        let r = db::get_host(&conn, host_id)?.ok_or_else(|| format!("主机 #{host_id} 不存在"))?;
        let s = db::get_secret(&conn, host_id)?;
        (r, s)
    };
    let secret = match raw_secret {
        Some(s) => Some(vault::maybe_decrypt(vault_state, &s)?),
        None => None,
    };
    let auth = match record.auth_type.as_str() {
        "agent" => Auth::Agent,
        "keyboard_interactive" => Auth::KeyboardInteractive,
        "key" => {
            let key_path = record
                .key_path
                .clone()
                .ok_or_else(|| "该主机未配置私钥路径".to_string())?;
            Auth::Key {
                key_path,
                passphrase: secret,
            }
        }
        _ => {
            let password =
                secret.ok_or_else(|| "该主机未保存密码，请编辑主机并填写密码".to_string())?;
            Auth::Password { password }
        }
    };
    Ok((record, auth))
}

/// 递归建立 SSH Handle（若指定了 `jump_host_id`，自动通过 `direct-tcpip` 隧道串联）。
#[allow(clippy::too_many_arguments)]
pub fn connect_handle_with_jump<'a>(
    db: SharedDb,
    vault_state: &'a vault::VaultState,
    host: &'a str,
    port: u16,
    username: &'a str,
    auth: &'a Auth,
    jump_host_id: Option<i64>,
    progress: Option<ProgressCb>,
    visited: &'a mut HashSet<i64>,
    depth: usize,
) -> Pin<
    Box<
        dyn Future<Output = Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String>>
            + Send
            + 'a,
    >,
> {
    connect_handle_with_jump_options(
        db,
        vault_state,
        host,
        port,
        username,
        auth,
        jump_host_id,
        progress,
        visited,
        depth,
        false,
    )
}

/// 同 `connect_handle_with_jump`，仅在目标主机一跳按需开启 `allow_agent_forward`。
#[allow(clippy::too_many_arguments)]
pub fn connect_handle_with_jump_options<'a>(
    db: SharedDb,
    vault_state: &'a vault::VaultState,
    host: &'a str,
    port: u16,
    username: &'a str,
    auth: &'a Auth,
    jump_host_id: Option<i64>,
    progress: Option<ProgressCb>,
    visited: &'a mut HashSet<i64>,
    depth: usize,
    allow_agent_forward: bool,
) -> Pin<
    Box<
        dyn Future<Output = Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String>>
            + Send
            + 'a,
    >,
> {
    connect_handle_with_jump_all(
        db,
        vault_state,
        host,
        port,
        username,
        auth,
        jump_host_id,
        progress,
        visited,
        depth,
        allow_agent_forward,
        None,
    )
}

/// 同 `connect_handle_with_jump_options`，支持在目标及跳板机链上传递 `auth_prompt`（MFA 质询）。
#[allow(clippy::too_many_arguments)]
pub fn connect_handle_with_jump_all<'a>(
    db: SharedDb,
    vault_state: &'a vault::VaultState,
    host: &'a str,
    port: u16,
    username: &'a str,
    auth: &'a Auth,
    jump_host_id: Option<i64>,
    progress: Option<ProgressCb>,
    visited: &'a mut HashSet<i64>,
    depth: usize,
    allow_agent_forward: bool,
    auth_prompt: Option<crate::ssh::AuthPromptCb>,
) -> Pin<
    Box<
        dyn Future<Output = Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String>>
            + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        let Some(jid) = jump_host_id else {
            let h = SshSession::connect_raw_with_all(
                db,
                host,
                port,
                username,
                auth,
                progress,
                allow_agent_forward,
                auth_prompt,
            )
            .await?;
            return Ok((h, Vec::new()));
        };
        if depth >= MAX_JUMP_DEPTH {
            return Err(format!("跳板机层级超过上限（最多 {MAX_JUMP_DEPTH} 层）"));
        }
        if !visited.insert(jid) {
            return Err(format!("检测到循环跳板机配置（主机 #{jid}）"));
        }
        let (jrec, jauth) = load_host_auth(&db, vault_state, jid)?;
        let jlabel = if jrec.label.is_empty() {
            format!("{}@{}:{}", jrec.username, jrec.hostname, jrec.port)
        } else {
            jrec.label.clone()
        };
        if let Some(ref cb) = progress {
            cb(
                "tcp",
                "info",
                &format!(
                    "正在连接跳板机 {jlabel} ({}:{}) …",
                    jrec.hostname, jrec.port
                ),
            );
        }

        let (jump_handle, mut keepers) = connect_handle_with_jump_all(
            db.clone(),
            vault_state,
            &jrec.hostname,
            jrec.port,
            &jrec.username,
            &jauth,
            jrec.jump_host_id,
            progress.clone(),
            visited,
            depth + 1,
            false,
            auth_prompt.clone(),
        )
        .await?;

        if let Some(ref cb) = progress {
            cb(
                "tcp",
                "info",
                &format!("通过跳板机 {jlabel} 建立隧道至 {host}:{port} …"),
            );
        }
        let channel = jump_handle
            .channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0)
            .await
            .map_err(|e| format!("跳板机 {jlabel} 转发到 {host}:{port} 失败: {e}"))?;
        let stream = channel.into_stream();
        if let Some(ref cb) = progress {
            cb("tcp", "ok", &format!("跳板机隧道已建立 → {host}:{port}"));
        }

        let target_handle = SshSession::connect_over_stream_with_all(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            0,
            Arc::new(std::sync::Mutex::new(HashMap::new())),
            allow_agent_forward,
            auth_prompt,
        )
        .await?;
        keepers.push(jump_handle);
        Ok((target_handle, keepers))
    })
}

pub async fn connect_saved_handle(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
) -> Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String> {
    let (record, auth) = load_host_auth(db, vault_state, host_id)?;
    let mut visited = HashSet::new();
    visited.insert(host_id);
    connect_handle_with_jump(
        db.clone(),
        vault_state,
        &record.hostname,
        record.port,
        &record.username,
        &auth,
        record.jump_host_id,
        None,
        &mut visited,
        0,
    )
    .await
}

pub async fn connect_saved_handle_rf(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_forwards: crate::ssh::RemoteForwardMap,
) -> Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String> {
    let (record, auth) = load_host_auth(db, vault_state, host_id)?;
    let mut visited = HashSet::new();
    visited.insert(host_id);
    connect_handle_with_jump_rf(
        db.clone(),
        vault_state,
        &record.hostname,
        record.port,
        &record.username,
        &auth,
        record.jump_host_id,
        None,
        &mut visited,
        0,
        remote_forwards,
    )
    .await
}

/// 递归建立 SSH Handle（支持远端转发回调映射）。
#[allow(clippy::too_many_arguments)]
pub fn connect_handle_with_jump_rf<'a>(
    db: SharedDb,
    vault_state: &'a vault::VaultState,
    host: &'a str,
    port: u16,
    username: &'a str,
    auth: &'a Auth,
    jump_host_id: Option<i64>,
    progress: Option<ProgressCb>,
    visited: &'a mut HashSet<i64>,
    depth: usize,
    remote_forwards: crate::ssh::RemoteForwardMap,
) -> Pin<
    Box<
        dyn Future<Output = Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String>>
            + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        let Some(jid) = jump_host_id else {
            let addr = format!("{host}:{port}");
            let tcp = tokio::time::timeout(
                std::time::Duration::from_secs(12),
                tokio::net::TcpStream::connect(&addr),
            )
            .await
            .map_err(|_| format!("连接 {addr} 超时（12s）"))?
            .map_err(|e| format!("无法连接到 {addr}: {e}"))?;
            let _ = tcp.set_nodelay(true);
            let h = SshSession::connect_over_stream_with_rf(
                db,
                tcp,
                host,
                port,
                username,
                auth,
                progress,
                0,
                remote_forwards,
            )
            .await?;
            return Ok((h, Vec::new()));
        };
        if depth >= MAX_JUMP_DEPTH {
            return Err(format!("跳板机层级超过上限（最多 {MAX_JUMP_DEPTH} 层）"));
        }
        if !visited.insert(jid) {
            return Err(format!("检测到循环跳板机配置（主机 #{jid}）"));
        }
        let (jrec, jauth) = load_host_auth(&db, vault_state, jid)?;
        let (jump_handle, mut keepers) = connect_handle_with_jump(
            db.clone(),
            vault_state,
            &jrec.hostname,
            jrec.port,
            &jrec.username,
            &jauth,
            jrec.jump_host_id,
            progress.clone(),
            visited,
            depth + 1,
        )
        .await?;
        let channel = jump_handle
            .channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0)
            .await
            .map_err(|e| format!("跳板机转发到 {host}:{port} 失败: {e}"))?;
        let target_handle = SshSession::connect_over_stream_with_rf(
            db,
            channel.into_stream(),
            host,
            port,
            username,
            auth,
            progress,
            0,
            remote_forwards,
        )
        .await?;
        keepers.push(jump_handle);
        Ok((target_handle, keepers))
    })
}

/// RFC 1928 SOCKS5 握手（无认证 + CONNECT IPv4 / Domain / IPv6）。
pub async fn read_socks5_connect_request<S>(stream: &mut S) -> Result<(String, u16), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut ver_n = [0u8; 2];
    stream
        .read_exact(&mut ver_n)
        .await
        .map_err(|e| format!("读取 SOCKS5 握手头失败: {e}"))?;
    if ver_n[0] != 0x05 {
        return Err("仅支持 SOCKS5 协议".into());
    }
    let mut methods = vec![0u8; ver_n[1] as usize];
    stream
        .read_exact(&mut methods)
        .await
        .map_err(|e| format!("读取 SOCKS5 认证方式失败: {e}"))?;
    if !methods.contains(&0x00) {
        let _ = stream.write_all(&[0x05, 0xFF]).await;
        return Err("客户端不支持无认证 SOCKS5".into());
    }
    stream
        .write_all(&[0x05, 0x00])
        .await
        .map_err(|e| format!("发送 SOCKS5 握手响应失败: {e}"))?;

    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|e| format!("读取 SOCKS5 请求失败: {e}"))?;
    if hdr[0] != 0x05 || hdr[1] != 0x01 {
        let _ = stream
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Err("仅支持 SOCKS5 CONNECT 命令".into());
    }
    let host = match hdr[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            stream
                .read_exact(&mut ip)
                .await
                .map_err(|e| format!("读取 IPv4 失败: {e}"))?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|e| format!("读取域名长度失败: {e}"))?;
            let mut domain = vec![0u8; len[0] as usize];
            stream
                .read_exact(&mut domain)
                .await
                .map_err(|e| format!("读取域名失败: {e}"))?;
            String::from_utf8(domain).map_err(|_| "SOCKS5 域名不是有效 UTF-8".to_string())?
        }
        0x04 => {
            let mut ip = [0u8; 16];
            stream
                .read_exact(&mut ip)
                .await
                .map_err(|e| format!("读取 IPv6 失败: {e}"))?;
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => {
            let _ = stream
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return Err("不支持的 SOCKS5 地址类型".into());
        }
    };
    let mut port_buf = [0u8; 2];
    stream
        .read_exact(&mut port_buf)
        .await
        .map_err(|e| format!("读取目标端口失败: {e}"))?;
    let port = u16::from_be_bytes(port_buf);
    if host.is_empty() || port == 0 {
        let _ = stream
            .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Err("无效的 SOCKS5 目标地址".into());
    }
    Ok((host, port))
}

pub async fn open_sftp(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
) -> Result<
    (
        SftpSession,
        Handle<ClientHandler>,
        Vec<Handle<ClientHandler>>,
    ),
    String,
> {
    let (handle, keepers) = connect_saved_handle(db, vault_state, host_id).await?;
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SFTP 会话通道失败: {e}"))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| format!("启动 SFTP 子系统失败: {e}"))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| format!("初始化 SFTP 会话失败: {e}"))?;
    Ok((sftp, handle, keepers))
}

#[derive(Debug, Clone, Serialize)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub perm: String,
    pub mtime: Option<u32>,
}

fn format_unix_mode(mode: u32, is_dir: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_dir {
        'd'
    } else if (mode & 0o170000) == 0o120000 {
        'l'
    } else {
        '-'
    });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

pub async fn sftp_list_dir(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    path: &str,
) -> Result<(String, Vec<SftpEntry>), String> {
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let target = if path.is_empty() || path == "~" {
        sftp.canonicalize(".")
            .await
            .map_err(|e| format!("无法解析主目录: {e}"))?
    } else {
        path.to_string()
    };
    let read_dir = sftp
        .read_dir(&target)
        .await
        .map_err(|e| format!("SFTP 读取目录 {target} 失败: {e}"))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let name = entry.file_name();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
            continue;
        }
        let meta = entry.metadata();
        let is_dir = meta.is_dir();
        let perm = format_unix_mode(meta.permissions.unwrap_or(0), is_dir);
        entries.push(SftpEntry {
            name,
            is_dir,
            size: meta.size.unwrap_or(0),
            perm,
            mtime: meta.mtime,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    drop(sftp);
    drop(handle);
    drop(keepers);
    Ok((target, entries))
}

pub async fn sftp_read_preview(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    path: &str,
) -> Result<String, String> {
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let mut file = sftp
        .open_with_flags(path, OpenFlags::READ)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let mut buf = vec![0u8; MAX_PREVIEW_BYTES];
    let mut total = 0usize;
    while total < MAX_PREVIEW_BYTES {
        let n = file
            .read(&mut buf[total..])
            .await
            .map_err(|e| format!("读取远程文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        total += n;
    }
    buf.truncate(total);
    drop(file);
    drop(sftp);
    drop(handle);
    drop(keepers);
    Ok(String::from_utf8_lossy(&buf).to_string())
}

#[derive(Debug, Clone, Serialize)]
pub struct SftpTextFile {
    pub path: String,
    pub content: String,
    pub size: u64,
    pub mtime: u64,
    pub perm: String,
    pub is_crlf: bool,
}

fn validate_text_edit_bytes(buf: &[u8]) -> Result<String, String> {
    if buf.len() > MAX_SFTP_EDIT_BYTES {
        return Err("文件超过 2 MiB，暂不支持在线编辑（请下载到本地编辑）".into());
    }
    if buf.contains(&0) {
        return Err("检测到二进制文件（含 NUL 字节），不支持文本编辑".into());
    }
    String::from_utf8(buf.to_vec()).map_err(|_| "文件不是有效的 UTF-8 文本，暂不支持在线编辑".into())
}

fn split_remote_parent_and_name(path: &str) -> Result<(&str, &str), String> {
    validate_operation_path(path)?;
    if !path.starts_with('/') {
        return Err("远程路径必须为绝对路径".into());
    }
    let idx = path.rfind('/').ok_or_else(|| "非法远程路径".to_string())?;
    let name = &path[idx + 1..];
    if name.is_empty() || matches!(name, "." | "..") || name.contains('\\') || name.chars().any(char::is_control) {
        return Err("非法文件名".into());
    }
    let dir = if idx == 0 { "/" } else { &path[..idx] };
    Ok((dir, name))
}

pub async fn sftp_read_text(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    path: &str,
) -> Result<SftpTextFile, String> {
    let (_dir, _name) = split_remote_parent_and_name(path)?;
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let meta = sftp
        .symlink_metadata(path)
        .await
        .map_err(|e| format!("读取文件信息失败: {e}"))?;
    if !meta.is_regular() {
        return Err("仅支持编辑普通文件（不支持目录、符号链接或特殊文件）".into());
    }
    if meta.size.unwrap_or(0) > MAX_SFTP_EDIT_BYTES as u64 {
        return Err("文件超过 2 MiB，暂不支持在线编辑（请下载到本地编辑）".into());
    }
    let mut file = sftp
        .open_with_flags(path, OpenFlags::READ)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let mut buf = Vec::with_capacity(meta.size.unwrap_or(0).min(MAX_SFTP_EDIT_BYTES as u64) as usize);
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut chunk)
            .await
            .map_err(|e| format!("读取远程文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_SFTP_EDIT_BYTES {
            return Err("文件超过 2 MiB，暂不支持在线编辑（请下载到本地编辑）".into());
        }
    }
    drop(file);
    drop(sftp);
    drop(handle);
    drop(keepers);
    let content = validate_text_edit_bytes(&buf)?;
    let is_crlf = content.contains("\r\n");
    Ok(SftpTextFile {
        path: path.to_owned(),
        size: buf.len() as u64,
        mtime: meta.mtime.unwrap_or(0) as u64,
        perm: format_unix_mode(meta.permissions.unwrap_or(0), false),
        is_crlf,
        content,
    })
}

pub async fn sftp_save_text(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    content: &str,
    overwrite: bool,
) -> Result<String, String> {
    let data = content.as_bytes();
    if data.len() > MAX_SFTP_EDIT_BYTES {
        return Err("保存内容超过 2 MiB 限制".into());
    }
    let (remote_dir, filename) = split_remote_parent_and_name(remote_path)?;
    sftp_upload_file(db, vault_state, host_id, remote_dir, filename, data, overwrite).await
}

pub async fn sftp_download_file(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    local_dir: &std::path::Path,
    filename: &str,
) -> Result<(String, u64), String> {
    sftp_download_file_with_progress(db, vault_state, host_id, remote_path, local_dir, filename, None, None).await
}

#[allow(clippy::too_many_arguments)]
pub async fn sftp_download_file_with_progress(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    local_dir: &std::path::Path,
    filename: &str,
    cancel: Option<Arc<AtomicBool>>,
    progress: Option<SftpProgressCb>,
) -> Result<(String, u64), String> {
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let expected_total = sftp
        .symlink_metadata(remote_path)
        .await
        .ok()
        .and_then(|m| m.size)
        .unwrap_or(0);
    let mut remote = sftp
        .open_with_flags(remote_path, OpenFlags::READ)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let dest = crate::zmodem::unique_download_path(&local_dir.to_path_buf(), filename);
    let mut local = tokio::fs::File::create_new(&dest)
        .await
        .map_err(|e| format!("创建本地文件失败: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    let res: Result<(), String> = async {
        loop {
            if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err("已取消下载".into());
            }
            let n = remote
                .read(&mut buf)
                .await
                .map_err(|e| format!("读取远程数据失败: {e}"))?;
            if n == 0 {
                break;
            }
            local
                .write_all(&buf[..n])
                .await
                .map_err(|e| format!("写入本地文件失败: {e}"))?;
            total += n as u64;
            if let Some(ref cb) = progress {
                cb(total, expected_total);
            }
        }
        local
            .flush()
            .await
            .map_err(|e| format!("写入本地文件失败: {e}"))
    }
    .await;
    drop(local);
    drop(remote);
    drop(sftp);
    drop(handle);
    drop(keepers);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    Ok((dest.to_string_lossy().to_string(), total))
}

fn validate_operation_path(path: &str) -> Result<(), String> {
    let last = path.rsplit('/').next().unwrap_or_default();
    if path.contains('\0') || matches!(last, "" | "." | "..") {
        return Err("拒绝操作根目录或非法路径".into());
    }
    Ok(())
}

#[cfg(test)]
async fn finish_upload<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    data: &[u8],
) -> Result<(), String> {
    finish_upload_with_progress(writer, data, None, None).await
}

async fn finish_upload_with_progress<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    data: &[u8],
    cancel: Option<&AtomicBool>,
    progress: Option<&SftpProgressCb>,
) -> Result<(), String> {
    let total = data.len() as u64;
    let mut sent = 0u64;
    for chunk in data.chunks(64 * 1024) {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("已取消上传".into());
        }
        writer
            .write_all(chunk)
            .await
            .map_err(|e| format!("上传数据失败: {e}"))?;
        sent += chunk.len() as u64;
        if let Some(cb) = progress {
            cb(sent, total);
        }
    }
    // russh-sftp 的 write_all 只保证请求入队，shutdown 等待所有 WRITE 与 CLOSE 应答。
    writer
        .shutdown()
        .await
        .map_err(|e| format!("服务器确认写入失败: {e}"))
}

pub async fn sftp_upload_file(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_dir: &str,
    filename: &str,
    data: &[u8],
    overwrite: bool,
) -> Result<String, String> {
    sftp_upload_file_with_progress(db, vault_state, host_id, remote_dir, filename, data, overwrite, None, None).await
}

#[allow(clippy::too_many_arguments)]
pub async fn sftp_upload_file_with_progress(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_dir: &str,
    filename: &str,
    data: &[u8],
    overwrite: bool,
    cancel: Option<Arc<AtomicBool>>,
    progress: Option<SftpProgressCb>,
) -> Result<String, String> {
    if data.len() > MAX_SFTP_UPLOAD_BYTES {
        return Err("单文件上传暂限制 64 MiB 以内".into());
    }
    validate_operation_path(filename)?;
    if filename.contains(['/', '\\']) || filename.chars().any(char::is_control) {
        return Err("非法文件名".into());
    }
    let (sftp, _handle, _keepers) = open_sftp(db, vault_state, host_id).await?;
    let dir = match remote_dir {
        "" | "~" => sftp
            .canonicalize(".")
            .await
            .map_err(|e| format!("无法解析主目录: {e}"))?,
        _ => remote_dir.to_owned(),
    };
    let base = dir.trim_end_matches('/');
    let dest = format!("{base}/{filename}");
    let existing = match sftp.symlink_metadata(&dest).await {
        Ok(meta) if !meta.is_regular() => return Err("拒绝覆盖目录、符号链接或特殊文件".into()),
        Ok(_) if !overwrite => return Err("目标文件已存在，请刷新目录再确认覆盖".into()),
        Ok(meta) => Some(meta),
        Err(russh_sftp::client::error::Error::Status(status))
            if status.status_code == russh_sftp::protocol::StatusCode::NoSuchFile =>
        {
            None
        }
        Err(e) => return Err(format!("检查目标文件失败: {e}")),
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let tmp = format!("{base}/.termix-{:032x}.part", u128::from_le_bytes(nonce));
    let mut attrs = russh_sftp::protocol::FileAttributes::empty();
    attrs.permissions = Some(0o600);
    let mut remote = sftp
        .open_with_flags_and_attributes(
            &tmp,
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
            attrs,
        )
        .await
        .map_err(|e| format!("创建远程临时文件失败: {e}"))?;
    let result = async {
        finish_upload_with_progress(&mut remote, data, cancel.as_deref(), progress.as_ref()).await?;
        if let Some(meta) = existing {
            let mut mode = russh_sftp::protocol::FileAttributes::empty();
            mode.permissions = meta.permissions.map(|v| v & 0o777);
            sftp.set_metadata(&tmp, mode)
                .await
                .map_err(|e| format!("保留文件权限失败: {e}"))?;
            if !sftp
                .posix_rename(&tmp, &dest)
                .await
                .map_err(|e| format!("替换远程文件失败: {e}"))?
            {
                return Err("服务器不支持原子覆盖，请换名上传，原文件已保留".into());
            }
        } else {
            sftp.rename(&tmp, &dest)
                .await
                .map_err(|e| format!("保存远程文件失败: {e}"))?;
        }
        Ok(dest)
    }
    .await;
    drop(remote);
    if result.is_err() {
        let _ = sftp.remove_file(&tmp).await;
    }
    result
}

pub async fn sftp_mkdir(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
) -> Result<(), String> {
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let res = sftp
        .create_dir(remote_path)
        .await
        .map_err(|e| format!("创建目录失败: {e}"));
    drop(sftp);
    drop(handle);
    drop(keepers);
    res
}

pub async fn sftp_rename(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    old_path: &str,
    new_path: &str,
) -> Result<(), String> {
    validate_operation_path(old_path)?;
    validate_operation_path(new_path)?;
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let res = sftp
        .rename(old_path, new_path)
        .await
        .map_err(|e| format!("重命名失败: {e}"));
    drop(sftp);
    drop(handle);
    drop(keepers);
    res
}

pub async fn sftp_remove(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    is_dir: bool,
) -> Result<(), String> {
    validate_operation_path(remote_path)?;
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let res = if is_dir {
        sftp.remove_dir(remote_path)
            .await
            .map_err(|e| format!("删除目录失败（请先清空目录）: {e}"))
    } else {
        sftp.remove_file(remote_path)
            .await
            .map_err(|e| format!("删除文件失败: {e}"))
    };
    drop(sftp);
    drop(handle);
    drop(keepers);
    res
}

pub fn parse_octal_mode(raw: &str) -> Result<u32, String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 4 || !s.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return Err("权限必须为 3~4 位八进制数字（如 644、755、0600）".into());
    }
    let val = u32::from_str_radix(s, 8).map_err(|_| "无效的八进制权限".to_string())?;
    if val > 0o777 {
        return Err("目前仅支持标准权限位 000 ~ 777".into());
    }
    Ok(val)
}

pub async fn sftp_chmod(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    mode: &str,
) -> Result<String, String> {
    validate_operation_path(remote_path)?;
    let bits = parse_octal_mode(mode)?;
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let meta = sftp
        .symlink_metadata(remote_path)
        .await
        .map_err(|e| format!("读取文件信息失败: {e}"))?;
    if meta.is_symlink() {
        return Err("拒绝直接修改符号链接权限".into());
    }
    let mut attrs = russh_sftp::protocol::FileAttributes::empty();
    attrs.permissions = Some(bits);
    let res = sftp
        .set_metadata(remote_path, attrs)
        .await
        .map_err(|e| format!("修改权限失败: {e}"));
    drop(sftp);
    drop(handle);
    drop(keepers);
    res?;
    Ok(format_unix_mode(bits, meta.is_dir()))
}

// ---------- 实时服务器监控（Linux /proc 采样） ----------

#[derive(Debug, Clone, Serialize)]
pub struct MonitorSample {
    pub cpu_total: u64,
    pub cpu_idle: u64,
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub disk_pct: u32,
    pub load: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub uptime_secs: u64,
}

// 注意：直接用无嵌套转义的扁平 POSIX shell 命令，避免 `sh -c '...'` + `\"` 在 dash/bash 上解析报错。
pub const MONITOR_PROBE_CMD: &str = "\
read -r _ u n s id io irq sirq st _ < /proc/stat 2>/dev/null || true\n\
echo \"CPU:$((u+n+s+id+io+irq+sirq+st)) $((id+io))\"\n\
awk '/MemTotal/{t=$2} /MemAvailable/{a=$2} END{print \"MEM:\" (t+0) \" \" (a+0)}' /proc/meminfo 2>/dev/null || true\n\
df -P / 2>/dev/null | awk 'NR==2{gsub(/%/,\"\",$5); print \"DISK:\" ($5+0)}' || true\n\
awk '{print \"LOAD:\" $1 \" \" $2 \" \" $3}' /proc/loadavg 2>/dev/null || true\n\
awk -F'[: ]+' 'NR>2 && $2!=\"lo\"{rx+=$3; tx+=$11} END{print \"NET:\" (rx+0) \" \" (tx+0)}' /proc/net/dev 2>/dev/null || true\n\
awk '{print \"UP:\" int($1)}' /proc/uptime 2>/dev/null || true";

pub fn parse_monitor_output(raw: &str) -> Option<MonitorSample> {
    let mut cpu_total = 0u64;
    let mut cpu_idle = 0u64;
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = 0u64;
    let mut disk_pct = 0u32;
    let mut load = String::new();
    let mut rx_bytes = 0u64;
    let mut tx_bytes = 0u64;
    let mut uptime_secs = 0u64;
    let mut saw_any = false;

    for line in raw.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("CPU:") {
            let mut it = rest.split_whitespace();
            cpu_total = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            cpu_idle = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            saw_any = true;
        } else if let Some(rest) = l.strip_prefix("MEM:") {
            let mut it = rest.split_whitespace();
            mem_total_kb = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            mem_avail_kb = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            saw_any = true;
        } else if let Some(rest) = l.strip_prefix("DISK:") {
            disk_pct = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = l.strip_prefix("LOAD:") {
            load = rest.trim().to_string();
        } else if let Some(rest) = l.strip_prefix("NET:") {
            let mut it = rest.split_whitespace();
            rx_bytes = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            tx_bytes = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = l.strip_prefix("UP:") {
            uptime_secs = rest.trim().parse().unwrap_or(0);
        }
    }
    if !saw_any {
        return None;
    }
    Some(MonitorSample {
        cpu_total,
        cpu_idle,
        mem_total_kb,
        mem_avail_kb,
        disk_pct,
        load,
        rx_bytes,
        tx_bytes,
        uptime_secs,
    })
}

// ---------- JSON 导入导出备份 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupHost {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub jump_host_id: Option<i64>,
    pub label: String,
    pub group_name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    pub key_path: Option<String>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default)]
    pub tmux_session: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupSnippet {
    pub label: String,
    pub group_name: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupBundle {
    pub app: String,
    pub version: String,
    pub exported_at: i64,
    pub includes_secrets: bool,
    pub groups: Vec<String>,
    pub hosts: Vec<BackupHost>,
    pub snippets: Vec<BackupSnippet>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupImportSummary {
    pub groups_added: usize,
    pub hosts_added: usize,
    pub snippets_added: usize,
}

pub const ENCRYPTED_BACKUP_FORMAT: &str = "termix-encrypted-backup-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedBackupEnvelope {
    pub app: String,
    pub format: String,
    pub kdf: String,
    pub salt: String,
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
    pub includes_secrets: bool,
    pub exported_at: i64,
}

pub fn is_encrypted_backup(json_text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json_text)
        .ok()
        .and_then(|v| v.get("format")?.as_str().map(|s| s == ENCRYPTED_BACKUP_FORMAT))
        .unwrap_or(false)
}

/// 生成密码保护的 AES-256-GCM + Argon2id 加密备份 JSON（`.enc.json`）。
pub fn build_encrypted_backup_json(
    conn: &rusqlite::Connection,
    vault_state: &vault::VaultState,
    include_secrets: bool,
    passphrase: &str,
) -> Result<String, String> {
    let plaintext = zeroize::Zeroizing::new(build_backup_json(conn, vault_state, include_secrets)?);
    let (salt, nonce, ciphertext) =
        vault::encrypt_bytes_with_password(passphrase, plaintext.as_bytes())?;
    let envelope = EncryptedBackupEnvelope {
        app: "Termix".to_string(),
        format: ENCRYPTED_BACKUP_FORMAT.to_string(),
        kdf: "argon2id".to_string(),
        salt: B64.encode(salt),
        cipher: "aes-256-gcm".to_string(),
        nonce: B64.encode(nonce),
        ciphertext: B64.encode(ciphertext),
        includes_secrets: include_secrets,
        exported_at: db::now_ts(),
    };
    serde_json::to_string_pretty(&envelope).map_err(|e| format!("序列化加密备份失败: {e}"))
}

/// 导入明文或加密备份 JSON（加密信封需要提供正确 `passphrase`）。
pub fn import_backup_json_with_password(
    conn: &mut rusqlite::Connection,
    vault_state: &vault::VaultState,
    json_text: &str,
    passphrase: Option<&str>,
) -> Result<BackupImportSummary, String> {
    if !is_encrypted_backup(json_text) {
        return import_backup_json(conn, vault_state, json_text);
    }
    let env: EncryptedBackupEnvelope =
        serde_json::from_str(json_text).map_err(|e| format!("解析加密备份信封失败: {e}"))?;
    if env.kdf != "argon2id" || env.cipher != "aes-256-gcm" {
        return Err("不支持的加密备份算法版本".to_string());
    }
    let pw = passphrase
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "此备份已加密，请输入备份密码".to_string())?;
    let salt = B64
        .decode(env.salt.as_bytes())
        .map_err(|_| "备份盐值格式损坏".to_string())?;
    let nonce = B64
        .decode(env.nonce.as_bytes())
        .map_err(|_| "备份 nonce 格式损坏".to_string())?;
    let ct = B64
        .decode(env.ciphertext.as_bytes())
        .map_err(|_| "备份密文格式损坏".to_string())?;
    let plain_bytes = vault::decrypt_bytes_with_password(pw, &salt, &nonce, &ct)?;
    let plain_text = std::str::from_utf8(plain_bytes.as_slice())
        .map_err(|_| "解密后的备份不是有效的 UTF-8 JSON".to_string())?;
    import_backup_json(conn, vault_state, plain_text)
}

pub fn build_backup_json(
    conn: &rusqlite::Connection,
    vault_state: &vault::VaultState,
    include_secrets: bool,
) -> Result<String, String> {
    let groups = db::list_groups(conn)?;
    let raw_hosts = db::list_hosts(conn)?;
    let mut hosts = Vec::with_capacity(raw_hosts.len());
    for h in raw_hosts {
        let secret = if include_secrets {
            match db::get_secret(conn, h.id)? {
                Some(s) if !s.is_empty() => Some(vault::maybe_decrypt(vault_state, &s)?),
                _ => None,
            }
        } else {
            None
        };
        hosts.push(BackupHost {
            id: Some(h.id),
            jump_host_id: h.jump_host_id,
            label: h.label,
            group_name: h.group_name,
            hostname: h.hostname,
            port: h.port,
            username: h.username,
            auth_type: h.auth_type,
            key_path: h.key_path,
            forward_agent: h.forward_agent,
            tmux_session: h.tmux_session,
            secret,
        });
    }
    let snippets = db::list_snippets(conn)?
        .into_iter()
        .map(|s| BackupSnippet {
            label: s.label,
            group_name: s.group_name,
            command: s.command,
        })
        .collect();
    let bundle = BackupBundle {
        app: "Termix".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at: db::now_ts(),
        includes_secrets: include_secrets,
        groups,
        hosts,
        snippets,
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| format!("序列化备份 JSON 失败: {e}"))
}

pub fn import_backup_json(
    conn: &mut rusqlite::Connection,
    vault_state: &vault::VaultState,
    json_text: &str,
) -> Result<BackupImportSummary, String> {
    let bundle: BackupBundle =
        serde_json::from_str(json_text).map_err(|e| format!("解析备份 JSON 失败: {e}"))?;

    // 若备份包含非空密码且当前主密码库已锁定，提前报错，避免静默丢密码或半导入
    let has_secrets = bundle
        .hosts
        .iter()
        .any(|h| h.secret.as_deref().map(|s| !s.is_empty()).unwrap_or(false));
    if has_secrets && vault::is_enabled(conn) && !vault_state.is_unlocked() {
        return Err("备份包含密码且凭据库已锁定，请先输入主密码解锁后再导入".to_string());
    }

    let mut existing_groups: HashSet<String> = db::list_groups(conn)?.into_iter().collect();
    let mut existing_snips: HashSet<(String, String)> = db::list_snippets(conn)?
        .into_iter()
        .map(|s| (s.label, s.command))
        .collect();

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启导入事务失败: {e}"))?;

    let mut groups_added = 0usize;
    for g in bundle.groups {
        let trimmed = g.trim();
        if !trimmed.is_empty() && existing_groups.insert(trimmed.to_owned()) {
            db::create_group(&tx, trimmed)?;
            groups_added += 1;
        }
    }

    let mut hosts_added = 0usize;
    // 逐层解析备份内的旧 ID，绝不把源库的主键直接用在目标库。
    let mut pending = bundle.hosts;
    let mut mapped = HashMap::new();
    let mut depths = HashMap::<i64, usize>::new();
    for _ in 0..=MAX_JUMP_DEPTH {
        if pending.is_empty() {
            break;
        }
        let mut deferred = Vec::new();
        for h in pending {
            let jump_host_id = match h.jump_host_id {
                None => None,
                Some(id) => match mapped.get(&id) {
                    Some(&local) => Some(local),
                    None => {
                        deferred.push(h);
                        continue;
                    }
                },
            };
            let depth = h.jump_host_id.map_or(0, |id| depths[&id] + 1usize);
            if depth > MAX_JUMP_DEPTH {
                return Err("备份中的跳板机层级过深，已取消导入".into());
            }
            if let Some(old_id) = h.id {
                if mapped.contains_key(&old_id) {
                    return Err("备份中存在重复主机 ID".into());
                }
                depths.insert(old_id, depth);
            }
            if h.hostname.trim().is_empty() {
                continue;
            }
            let port = if h.port == 0 { 22 } else { h.port };
            let username = if h.username.trim().is_empty() {
                "root".to_string()
            } else {
                h.username
            };
            if let Some(existing) = db::find_host(&tx, &h.hostname, port, &username, jump_host_id)?
            {
                if let Some(old_id) = h.id {
                    mapped.insert(old_id, existing);
                }
                continue;
            }
            let input = db::HostInput {
                id: None,
                label: h.label,
                group_name: if h.group_name.trim().is_empty() {
                    "默认".to_string()
                } else {
                    h.group_name
                },
                hostname: h.hostname,
                port,
                username,
                auth_type: match h.auth_type.as_str() {
                    "key" => "key".into(),
                    "agent" => "agent".into(),
                    "keyboard_interactive" => "keyboard_interactive".into(),
                    _ => "password".into(),
                },
                key_path: h.key_path,
                jump_host_id,
                forward_agent: h.forward_agent,
                tmux_session: h.tmux_session,
                secret: None,
            };
            let new_id = db::save_host(&tx, &input)?;
            if let Some(sec) = h.secret.as_deref() {
                if !sec.is_empty() {
                    let stored = vault::maybe_encrypt(&tx, vault_state, sec)?;
                    db::set_secret(&tx, new_id, &stored)?;
                }
            }
            if let Some(old_id) = h.id {
                mapped.insert(old_id, new_id);
            }
            hosts_added += 1;
        }
        pending = deferred;
    }
    if !pending.is_empty() {
        return Err("备份中的跳板机缺失、循环引用或层级过深，已取消导入".into());
    }

    let mut snippets_added = 0usize;
    for s in bundle.snippets {
        if s.label.trim().is_empty() || s.command.trim().is_empty() {
            continue;
        }
        if !existing_snips.insert((s.label.clone(), s.command.clone())) {
            continue;
        }
        let input = db::SnippetInput {
            id: None,
            label: s.label,
            group_name: s.group_name,
            command: s.command,
        };
        db::save_snippet(&tx, &input)?;
        snippets_added += 1;
    }

    tx.commit().map_err(|e| format!("提交导入事务失败: {e}"))?;

    Ok(BackupImportSummary {
        groups_added,
        hosts_added,
        snippets_added,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn upload_waits_for_write_and_close_status() {
        // 内存 SFTP v3 对端，分别在 WRITE、CLOSE 返回错误。
        for fail_at in [0u8, 6, 4] {
            let (client, mut peer) = tokio::io::duplex(1024);
            let server = tokio::spawn(async move {
                for kind in [1u8, 3, 6, 4] {
                    let len = peer.read_u32().await.unwrap();
                    let mut request = vec![0; len as usize];
                    peer.read_exact(&mut request).await.unwrap();
                    assert_eq!(request[0], kind);
                    let reply = match kind {
                        1 => vec![2, 0, 0, 0, 3], // VERSION
                        3 => [&[102][..], &request[1..5], &[0, 0, 0, 1, b'f']].concat(),
                        _ => {
                            let status = if fail_at == kind { 4u32 } else { 0 };
                            [&[101][..], &request[1..5], &status.to_be_bytes(), &[0; 8]].concat()
                        }
                    };
                    peer.write_u32(reply.len() as u32).await.unwrap();
                    peer.write_all(&reply).await.unwrap();
                    if kind == fail_at {
                        break;
                    }
                }
            });
            let session = SftpSession::new(client).await.unwrap();
            let mut remote = session.create("test").await.unwrap();
            let result = finish_upload(&mut remote, b"content").await;
            server.await.unwrap();
            assert_eq!(result.is_ok(), fail_at == 0, "{result:?}");
        }
    }

    #[test]
    fn rejects_special_paths_without_normalizing_names() {
        for path in ["", "/", "//", ".", "..", "/dir/..", "/dir/.", "/dir/\0"] {
            assert!(validate_operation_path(path).is_err());
        }
        for path in ["/dir/report ", "/dir/ ", "/dir/.. "] {
            assert!(validate_operation_path(path).is_ok());
        }
    }

    #[test]
    fn backup_rejects_forward_order_chain_exceeding_depth() {
        let vault = vault::VaultState::default();
        let mut db = db::init(std::path::Path::new(":memory:")).unwrap();
        let hosts: Vec<_> = (0..=MAX_JUMP_DEPTH + 1)
            .map(|i| {
                serde_json::json!({
                    "id": i, "jump_host_id": i.checked_sub(1), "hostname": i.to_string(),
                    "label": "test", "group_name": "test", "username": "root",
                    "auth_type": "password", "port": 22
                })
            })
            .collect();
        let json = serde_json::json!({
            "app":"Termix", "version":"0", "exported_at":0, "includes_secrets":false,
            "hosts":hosts, "groups":[], "snippets":[]
        });
        assert!(import_backup_json(&mut db, &vault, &json.to_string()).is_err());
        assert!(db::list_hosts(&db).unwrap().is_empty());
    }

    #[test]
    fn backup_remaps_routes_across_databases_and_rolls_back_missing_jumps() {
        let vault = vault::VaultState::default();
        let mut source = db::init(std::path::Path::new(":memory:")).unwrap();
        let mut target = db::init(std::path::Path::new(":memory:")).unwrap();
        let mut input = db::HostInput {
            id: None,
            label: "gateway".into(),
            hostname: "gateway".into(),
            port: 22,
            username: "root".into(),
            group_name: "test".into(),
            auth_type: "password".into(),
            key_path: None,
            jump_host_id: None,
            forward_agent: false,
            tmux_session: None,
            secret: None,
        };
        let gateway = db::save_host(&source, &input).unwrap();
        input.hostname = "app".into();
        input.label = "app".into();
        db::save_host(&target, &input).unwrap(); // 同地址直连必须保留
        input.jump_host_id = Some(gateway);
        db::save_host(&source, &input).unwrap();
        assert!(db::delete_host(&source, gateway).is_err());
        let json = build_backup_json(&source, &vault, false).unwrap();
        let mut bundle: BackupBundle = serde_json::from_str(&json).unwrap();
        bundle.hosts.sort_by_key(|h| h.jump_host_id.is_none());
        let json = serde_json::to_string(&bundle).unwrap();
        assert_eq!(
            import_backup_json(&mut target, &vault, &json)
                .unwrap()
                .hosts_added,
            2
        );
        let local = db::find_host(&target, "gateway", 22, "root", None)
            .unwrap()
            .unwrap();
        assert_ne!(gateway, local);
        assert!(db::find_host(&target, "app", 22, "root", Some(local))
            .unwrap()
            .is_some());
        assert_eq!(
            import_backup_json(&mut target, &vault, &json)
                .unwrap()
                .hosts_added,
            0
        );
        bundle.hosts[0].jump_host_id = Some(999);
        bundle.hosts[1].hostname = "other".into();
        let invalid = serde_json::to_string(&bundle).unwrap();
        assert!(import_backup_json(&mut source, &vault, &invalid).is_err());
        assert_eq!(db::list_hosts(&source).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn parses_socks5_connect_requests() {
        // IPv4 CONNECT 127.0.0.1:8080
        let (mut client, mut server) = tokio::io::duplex(128);
        let t = tokio::spawn(async move {
            client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
            let mut resp = [0u8; 2];
            client.read_exact(&mut resp).await.unwrap();
            assert_eq!(resp, [0x05, 0x00]);
            client
                .write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0x1F, 0x90])
                .await
                .unwrap();
        });
        assert_eq!(
            read_socks5_connect_request(&mut server).await.unwrap(),
            ("127.0.0.1".to_string(), 8080)
        );
        t.await.unwrap();

        // Domain CONNECT example.com:443
        let (mut client, mut server) = tokio::io::duplex(128);
        let t = tokio::spawn(async move {
            client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
            let mut resp = [0u8; 2];
            client.read_exact(&mut resp).await.unwrap();
            let mut req = vec![0x05, 0x01, 0x00, 0x03, 11];
            req.extend_from_slice(b"example.com");
            req.extend_from_slice(&443u16.to_be_bytes());
            client.write_all(&req).await.unwrap();
        });
        assert_eq!(
            read_socks5_connect_request(&mut server).await.unwrap(),
            ("example.com".to_string(), 443)
        );
        t.await.unwrap();

        // Rejects non-no-auth
        let (mut client, mut server) = tokio::io::duplex(128);
        let t = tokio::spawn(async move {
            client.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
            let mut resp = [0u8; 2];
            client.read_exact(&mut resp).await.unwrap();
            assert_eq!(resp, [0x05, 0xFF]);
        });
        assert!(read_socks5_connect_request(&mut server).await.is_err());
        t.await.unwrap();
    }

    #[tokio::test]
    async fn upload_respects_cancel_flag_and_emits_progress() {
        let data = vec![b'x'; 200 * 1024];
        let cancel = AtomicBool::new(true);
        let mut sink = Vec::new();
        assert!(finish_upload_with_progress(&mut sink, &data, Some(&cancel), None).await.is_err());
        assert!(sink.is_empty());

        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_c = seen.clone();
        let cb: SftpProgressCb = Arc::new(move |done, total| {
            seen_c.lock().unwrap().push((done, total));
        });
        let mut ok_sink = Vec::new();
        finish_upload_with_progress(&mut ok_sink, &data, None, Some(&cb)).await.unwrap();
        let events = seen.lock().unwrap();
        assert!(!events.is_empty());
        assert_eq!(events.last().copied(), Some((data.len() as u64, data.len() as u64)));
    }

    #[test]
    fn validates_octal_chmod_modes() {
        assert_eq!(parse_octal_mode("644").unwrap(), 0o644);
        assert_eq!(parse_octal_mode("0755").unwrap(), 0o755);
        assert_eq!(parse_octal_mode("600").unwrap(), 0o600);
        assert!(parse_octal_mode("").is_err());
        assert!(parse_octal_mode("888").is_err());
        assert!(parse_octal_mode("4755").is_err());
        assert!(parse_octal_mode("rwxr").is_err());
    }

    #[test]
    fn validates_remote_text_edit_paths_and_content() {
        assert_eq!(split_remote_parent_and_name("/etc/nginx/nginx.conf").unwrap(), ("/etc/nginx", "nginx.conf"));
        assert_eq!(split_remote_parent_and_name("/hosts").unwrap(), ("/", "hosts"));
        assert!(split_remote_parent_and_name("relative.txt").is_err());
        assert!(split_remote_parent_and_name("/etc/").is_err());
        assert!(split_remote_parent_and_name("/etc/..").is_err());
        assert!(split_remote_parent_and_name("/tmp/bad\0name").is_err());

        assert_eq!(validate_text_edit_bytes(b"hello\nworld").unwrap(), "hello\nworld");
        assert!(validate_text_edit_bytes(b"bin\0data").is_err());
        assert!(validate_text_edit_bytes(&[0xff, 0xfe]).is_err());
        let too_big = vec![b'a'; MAX_SFTP_EDIT_BYTES + 1];
        assert!(validate_text_edit_bytes(&too_big).is_err());
    }

    #[test]
    fn parses_linux_monitor_sample() {
        let raw = "CPU:1000 750\nMEM:8192000 4096000\nDISK:42\nLOAD:0.15 0.20 0.18\nNET:10240 20480\nUP:86400\n";
        let s = parse_monitor_output(raw).unwrap();
        assert_eq!(s.cpu_total, 1000);
        assert_eq!(s.cpu_idle, 750);
        assert_eq!(s.mem_total_kb, 8192000);
        assert_eq!(s.mem_avail_kb, 4096000);
        assert_eq!(s.disk_pct, 42);
        assert_eq!(s.load, "0.15 0.20 0.18");
        assert_eq!(s.rx_bytes, 10240);
        assert_eq!(s.tx_bytes, 20480);
        assert_eq!(s.uptime_secs, 86400);
    }

    #[test]
    fn backup_export_and_import_deduplicates() {
        let db_path = std::env::temp_dir().join(format!("termix-bak-{}.db", std::process::id()));
        let conn = db::init(&db_path).unwrap();
        let vs = vault::VaultState::default();
        db::create_group(&conn, "Prod").unwrap();
        let hid = db::save_host(
            &conn,
            &db::HostInput {
                id: None,
                label: "App".into(),
                group_name: "Prod".into(),
                hostname: "10.0.0.5".into(),
                port: 22,
                username: "root".into(),
                auth_type: "password".into(),
                key_path: None,
                jump_host_id: None,
                forward_agent: false,
                tmux_session: None,
                secret: None,
            },
        )
        .unwrap();
        db::set_secret(&conn, hid, "pw-123").unwrap();
        db::save_snippet(
            &conn,
            &db::SnippetInput {
                id: None,
                label: "List".into(),
                group_name: "Sys".into(),
                command: "ls -la".into(),
            },
        )
        .unwrap();

        let json_redacted = build_backup_json(&conn, &vs, false).unwrap();
        assert!(!json_redacted.contains("pw-123"));

        // Importing into same DB deduplicates cleanly
        let mut conn = conn;
        let sum = import_backup_json(&mut conn, &vs, &json_redacted).unwrap();
        assert_eq!(sum.hosts_added, 0);
        assert_eq!(sum.snippets_added, 0);

        // Importing into fresh DB restores cleanly
        let db_path2 = std::env::temp_dir().join(format!("termix-bak2-{}.db", std::process::id()));
        let mut conn2 = db::init(&db_path2).unwrap();
        let json_full = build_backup_json(&conn, &vs, true).unwrap();
        let sum2 = import_backup_json(&mut conn2, &vs, &json_full).unwrap();
        assert_eq!(sum2.hosts_added, 1);
        assert_eq!(sum2.snippets_added, 1);
        assert_eq!(
            db::get_secret(&conn2, 1).unwrap().as_deref(),
            Some("pw-123")
        );

        drop(conn);
        drop(conn2);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&db_path2);
    }

    #[test]
    fn encrypted_backup_roundtrip_and_tamper_rejection() {
        let src = db::init(std::path::Path::new(":memory:")).unwrap();
        let vs = vault::VaultState::default();
        let gw_id = db::save_host(
            &src,
            &db::HostInput {
                id: None,
                label: "Bastion".into(),
                group_name: "Ops".into(),
                hostname: "gw.example.com".into(),
                port: 22,
                username: "ops".into(),
                auth_type: "password".into(),
                key_path: None,
                jump_host_id: None,
                forward_agent: true,
                tmux_session: None,
                secret: None,
            },
        )
        .unwrap();
        db::set_secret(&src, gw_id, "top-secret-99").unwrap();

        // Short password rejected
        assert!(build_encrypted_backup_json(&src, &vs, true, "12345").is_err());

        let enc = build_encrypted_backup_json(&src, &vs, true, "strong-backup-pw").unwrap();
        assert!(is_encrypted_backup(&enc));
        assert!(!enc.contains("top-secret-99"));
        assert!(!enc.contains("gw.example.com"));

        // Missing password & wrong password rejected without writing anything
        let mut dst = db::init(std::path::Path::new(":memory:")).unwrap();
        assert!(import_backup_json_with_password(&mut dst, &vs, &enc, None).is_err());
        assert!(import_backup_json_with_password(&mut dst, &vs, &enc, Some("wrong-pw")).is_err());
        assert_eq!(db::list_hosts(&dst).unwrap().len(), 0);

        // Tampered ciphertext rejected
        let mut env: EncryptedBackupEnvelope = serde_json::from_str(&enc).unwrap();
        let mut raw_ct = B64.decode(env.ciphertext.as_bytes()).unwrap();
        raw_ct[0] ^= 0x01;
        env.ciphertext = B64.encode(raw_ct);
        let tampered = serde_json::to_string(&env).unwrap();
        assert!(import_backup_json_with_password(
            &mut dst,
            &vs,
            &tampered,
            Some("strong-backup-pw")
        )
        .is_err());
        assert_eq!(db::list_hosts(&dst).unwrap().len(), 0);

        // Valid password restores host, forward_agent flag, and secret
        let sum = import_backup_json_with_password(
            &mut dst,
            &vs,
            &enc,
            Some("strong-backup-pw"),
        )
        .unwrap();
        assert_eq!(sum.hosts_added, 1);
        let hosts = db::list_hosts(&dst).unwrap();
        assert_eq!(hosts[0].hostname, "gw.example.com");
        assert!(hosts[0].forward_agent);
        assert_eq!(
            db::get_secret(&dst, hosts[0].id).unwrap().as_deref(),
            Some("top-secret-99")
        );

        // Backward compatibility: plaintext backup still imports cleanly
        let plain = build_backup_json(&src, &vs, false).unwrap();
        assert!(!is_encrypted_backup(&plain));
        let mut dst2 = db::init(std::path::Path::new(":memory:")).unwrap();
        let sum_plain = import_backup_json_with_password(&mut dst2, &vs, &plain, None).unwrap();
        assert_eq!(sum_plain.hosts_added, 1);
        assert!(db::get_secret(&dst2, 1).unwrap().is_none());
    }
}
