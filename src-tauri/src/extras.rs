//! 高级功能模块：
//! - ProxyJump 链式跳板机连接（递归解析 `jump_host_id`，防环路 + 深度上限 5）
//! - 真正的 `russh-sftp 4.0` 文件浏览、预览、建目录、重命名、删除、上传、下载
//! - 轻量 Linux `/proc` 实时服务器监控采样解析
//! - 主机簿 / 分组 / Snippets JSON 导入导出备份

use crate::db;
use crate::ssh::{Auth, ClientHandler, ProgressCb, SharedDb, SshSession};
use crate::vault;
use russh::client::Handle;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_JUMP_DEPTH: usize = 5;
const MAX_PREVIEW_BYTES: usize = 64 * 1024;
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
        "key" => {
            let key_path = record
                .key_path
                .clone()
                .ok_or_else(|| "该主机未配置私钥路径".to_string())?;
            Auth::Key { key_path, passphrase: secret }
        }
        _ => {
            let password = secret.ok_or_else(|| {
                "该主机未保存密码，请编辑主机并填写密码".to_string()
            })?;
            Auth::Password { password }
        }
    };
    Ok((record, auth))
}

/// 递归建立 SSH Handle（若指定了 `jump_host_id`，自动通过 `direct-tcpip` 隧道串联）。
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
) -> Pin<Box<dyn Future<Output = Result<(Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String>> + Send + 'a>> {
    Box::pin(async move {
        let Some(jid) = jump_host_id else {
            let h = SshSession::connect_raw_with_progress(db, host, port, username, auth, progress).await?;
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
            cb("tcp", "info", &format!("正在连接跳板机 {jlabel} ({}:{}) …", jrec.hostname, jrec.port));
        }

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

        if let Some(ref cb) = progress {
            cb("tcp", "info", &format!("通过跳板机 {jlabel} 建立隧道至 {host}:{port} …"));
        }
        let channel = jump_handle
            .channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0)
            .await
            .map_err(|e| format!("跳板机 {jlabel} 转发到 {host}:{port} 失败: {e}"))?;
        let stream = channel.into_stream();
        if let Some(ref cb) = progress {
            cb("tcp", "ok", &format!("跳板机隧道已建立 → {host}:{port}"));
        }

        let target_handle = SshSession::connect_over_stream(
            db, stream, host, port, username, auth, progress, 0,
        )
        .await?;
        keepers.push(jump_handle);
        Ok((target_handle, keepers))
    })
}

/// 通过 `russh-sftp` 在指定主机上打开真实 SFTP 会话。
pub async fn open_sftp(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
) -> Result<(SftpSession, Handle<ClientHandler>, Vec<Handle<ClientHandler>>), String> {
    let (record, auth) = load_host_auth(db, vault_state, host_id)?;
    let mut visited = HashSet::new();
    visited.insert(host_id);
    let (handle, keepers) = connect_handle_with_jump(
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
    .await?;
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
    s.push(if is_dir { 'd' } else if (mode & 0o170000) == 0o120000 { 'l' } else { '-' });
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
    let target = if path.trim().is_empty() || path.trim() == "~" {
        sftp.canonicalize(".")
            .await
            .unwrap_or_else(|_| "/".to_string())
    } else {
        path.trim().to_string()
    };
    let read_dir = sftp
        .read_dir(&target)
        .await
        .map_err(|e| format!("SFTP 读取目录 {target} 失败: {e}"))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let name = entry.file_name();
        if name == "." || name == ".." {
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
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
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

pub async fn sftp_download_file(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_path: &str,
    local_dir: &std::path::Path,
    filename: &str,
) -> Result<(String, u64), String> {
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let mut remote = sftp
        .open_with_flags(remote_path, OpenFlags::READ)
        .await
        .map_err(|e| format!("打开远程文件失败: {e}"))?;
    let dest = crate::zmodem::unique_download_path(&local_dir.to_path_buf(), filename);
    let mut local = tokio::fs::File::create(&dest)
        .await
        .map_err(|e| format!("创建本地文件失败: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    let res: Result<(), String> = async {
        loop {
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
        }
        Ok(())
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

pub async fn sftp_upload_file(
    db: &SharedDb,
    vault_state: &vault::VaultState,
    host_id: i64,
    remote_dir: &str,
    filename: &str,
    data: &[u8],
) -> Result<String, String> {
    if data.len() > MAX_SFTP_UPLOAD_BYTES {
        return Err("单文件上传暂限制 64 MiB 以内".to_string());
    }
    let safe_name = filename
        .chars()
        .map(|c| if c == '/' || c == '\\' || c == '\0' || c.is_control() { '_' } else { c })
        .collect::<String>()
        .trim()
        .to_string();
    if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        return Err("非法文件名".to_string());
    }
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let base_dir = if remote_dir.trim().is_empty() || remote_dir.trim() == "~" {
        sftp.canonicalize(".")
            .await
            .unwrap_or_else(|_| "/".to_string())
    } else {
        remote_dir.trim().to_string()
    };
    let base = base_dir.trim_end_matches('/');
    let remote_path = if base.is_empty() {
        format!("/{safe_name}")
    } else {
        format!("{base}/{safe_name}")
    };
    let mut remote = sftp
        .open_with_flags(&remote_path, OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE)
        .await
        .map_err(|e| format!("创建远程文件失败: {e}"))?;
    for chunk in data.chunks(64 * 1024) {
        remote
            .write_all(chunk)
            .await
            .map_err(|e| format!("上传数据失败: {e}"))?;
    }
    drop(remote);
    drop(sftp);
    drop(handle);
    drop(keepers);
    Ok(remote_path)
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
    if old_path.contains('\0') || new_path.contains('\0') || old_path.trim().is_empty() || new_path.trim().is_empty() {
        return Err("非法路径".to_string());
    }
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
    let trimmed = remote_path.trim();
    if trimmed.is_empty() || trimmed == "/" || trimmed == "." || trimmed == ".." || trimmed.contains('\0') {
        return Err("拒绝删除根目录或非法路径".to_string());
    }
    let (sftp, handle, keepers) = open_sftp(db, vault_state, host_id).await?;
    let res = if is_dir {
        sftp.remove_dir(trimmed)
            .await
            .map_err(|e| format!("删除目录失败（请先清空目录）: {e}"))
    } else {
        sftp.remove_file(trimmed)
            .await
            .map_err(|e| format!("删除文件失败: {e}"))
    };
    drop(sftp);
    drop(handle);
    drop(keepers);
    res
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
    pub label: String,
    pub group_name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    pub key_path: Option<String>,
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
            label: h.label,
            group_name: h.group_name,
            hostname: h.hostname,
            port: h.port,
            username: h.username,
            auth_type: h.auth_type,
            key_path: h.key_path,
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

    let existing_groups: HashSet<String> = db::list_groups(conn)?.into_iter().collect();
    let existing_snips: HashSet<(String, String)> = db::list_snippets(conn)?
        .into_iter()
        .map(|s| (s.label, s.command))
        .collect();

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启导入事务失败: {e}"))?;

    let mut groups_added = 0usize;
    for g in bundle.groups {
        let trimmed = g.trim();
        if !trimmed.is_empty() && !existing_groups.contains(trimmed) {
            if db::create_group(&tx, trimmed).is_ok() {
                groups_added += 1;
            }
        }
    }

    let mut hosts_added = 0usize;
    for h in bundle.hosts {
        if h.hostname.trim().is_empty() {
            continue;
        }
        let port = if h.port == 0 { 22 } else { h.port };
        let username = if h.username.trim().is_empty() {
            "root".to_string()
        } else {
            h.username
        };
        if db::find_host(&tx, &h.hostname, port, &username)?.is_some() {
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
            auth_type: if h.auth_type == "key" { "key".into() } else { "password".into() },
            key_path: h.key_path,
            jump_host_id: None,
            secret: None,
        };
        let new_id = db::save_host(&tx, &input)?;
        if let Some(sec) = h.secret.as_deref() {
            if !sec.is_empty() {
                let stored = vault::maybe_encrypt(&tx, vault_state, sec)?;
                db::set_secret(&tx, new_id, &stored)?;
            }
        }
        hosts_added += 1;
    }

    let mut snippets_added = 0usize;
    for s in bundle.snippets {
        if s.label.trim().is_empty() || s.command.trim().is_empty() {
            continue;
        }
        if existing_snips.contains(&(s.label.clone(), s.command.clone())) {
            continue;
        }
        let input = db::SnippetInput {
            id: None,
            label: s.label,
            group_name: s.group_name,
            command: s.command,
        };
        if db::save_snippet(&tx, &input).is_ok() {
            snippets_added += 1;
        }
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
        assert_eq!(db::get_secret(&conn2, 1).unwrap().as_deref(), Some("pw-123"));

        drop(conn);
        drop(conn2);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&db_path2);
    }
}
