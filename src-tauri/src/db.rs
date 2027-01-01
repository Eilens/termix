//! M2：主机簿与 known_hosts 的 SQLite 存储层。
//!
//! - `hosts` 表：保存主机条目（地址/端口/用户/认证方式），**不含密码**。
//! - 密码/私钥口令保存在本地 SQLite 的 `secrets` 表中（macOS/Linux 启动时自动将目录设为 `0700`、库文件设为 `0600`）。
//! - `known_hosts` 表：TOFU（首次信任并记录）模式的服务器公钥指纹。

use rusqlite::{Connection, params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// 主机条目（数据库行，不含凭据）。
#[derive(Debug, Clone, Serialize)]
pub struct HostRecord {
    pub id: i64,
    pub label: String,
    pub group_name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    pub key_path: Option<String>,
    /// 可选跳板机 ID（ProxyJump 链式连接）。
    pub jump_host_id: Option<i64>,
    /// 是否启用 SSH Agent 转发（`-A`，仅建议在完全信任的主机上开启）。
    pub forward_agent: bool,
    /// 可选自动接入的远程 `tmux` 会话名（`[A-Za-z0-9._-]{1,64}`）。
    pub tmux_session: Option<String>,
    /// 最近一次连接成功的时间戳（秒）；None = 从未连过
    pub last_connected_at: Option<i64>,
}

/// 前端提交的保存请求。`secret` 仅在保存时进入本地加密/明文凭据表，从不回传前端。
#[derive(Debug, Clone, Deserialize)]
pub struct HostInput {
    pub id: Option<i64>,
    pub label: String,
    #[serde(default)]
    pub group_name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub jump_host_id: Option<i64>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default)]
    pub tmux_session: Option<String>,
    /// None = 不修改已存凭据；Some("") = 清除；Some(非空) = 写入。
    #[serde(default)]
    pub secret: Option<String>,
}

pub fn init(path: &std::path::Path) -> Result<Connection, String> {
    let conn = Connection::open(path).map_err(|e| format!("打开数据库失败: {e}"))?;
    // 开启 WAL 模式与 busy_timeout，避免多窗口同时读写时出现 database is locked
    let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS hosts (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            label       TEXT NOT NULL,
            group_name  TEXT NOT NULL DEFAULT '默认',
            hostname    TEXT NOT NULL,
            port        INTEGER NOT NULL DEFAULT 22,
            username    TEXT NOT NULL,
            auth_type   TEXT NOT NULL DEFAULT 'password',
            key_path    TEXT,
            created_at  INTEGER NOT NULL,
            updated_at  INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_hosts_group ON hosts(group_name);
        CREATE TABLE IF NOT EXISTS known_hosts (
            target      TEXT PRIMARY KEY,   -- 'host:port'
            fingerprint TEXT NOT NULL,      -- 'SHA256:...'
            first_seen  INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("初始化数据表失败: {e}"))?;
    // 迁移：老库补列（列已存在时报错，忽略）
    let _ = conn.execute("ALTER TABLE hosts ADD COLUMN last_connected_at INTEGER", []);
    let _ = conn.execute("ALTER TABLE hosts ADD COLUMN jump_host_id INTEGER", []);
    let _ = conn.execute("ALTER TABLE hosts ADD COLUMN forward_agent INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE hosts ADD COLUMN tmux_session TEXT", []);
    // 凭据表（替代 keyring，个人工具本地存储）
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS secrets (
            host_id INTEGER PRIMARY KEY,
            secret  TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS keychain (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            label      TEXT NOT NULL,
            kind       TEXT NOT NULL DEFAULT 'password',
            username   TEXT NOT NULL DEFAULT '',
            key_path   TEXT,
            secret     TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS snippets (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            label      TEXT NOT NULL,
            group_name TEXT NOT NULL DEFAULT '默认',
            command    TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS port_forwards (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            label       TEXT NOT NULL,
            host_id     INTEGER NOT NULL,
            fwd_type    TEXT NOT NULL DEFAULT 'local',
            local_host  TEXT NOT NULL DEFAULT '127.0.0.1',
            local_port  INTEGER NOT NULL,
            remote_host TEXT NOT NULL DEFAULT '127.0.0.1',
            remote_port INTEGER NOT NULL,
            created_at  INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS logs (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            ts      INTEGER NOT NULL,
            level   TEXT NOT NULL,
            target  TEXT NOT NULL,
            message TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS groups (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            name       TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("初始化扩展表失败: {e}"))?;
    Ok(conn)
}

/// 写入凭据（密码/私钥口令）。
pub fn set_secret(conn: &Connection, host_id: i64, secret: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO secrets (host_id, secret) VALUES (?1, ?2)",
        params![host_id, secret],
    )
    .map_err(|e| format!("写入凭据失败: {e}"))?;
    Ok(())
}

/// 读取凭据。
pub fn get_secret(conn: &Connection, host_id: i64) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT secret FROM secrets WHERE host_id = ?1",
        params![host_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("读取凭据失败: {e}"))
}

/// 删除凭据。
pub fn delete_secret(conn: &Connection, host_id: i64) {
    let _ = conn.execute("DELETE FROM secrets WHERE host_id = ?1", params![host_id]);
}

fn row_to_host(row: &rusqlite::Row<'_>) -> rusqlite::Result<HostRecord> {
    Ok(HostRecord {
        id: row.get(0)?,
        label: row.get(1)?,
        group_name: row.get(2)?,
        hostname: row.get(3)?,
        port: row.get::<_, i64>(4)? as u16,
        username: row.get(5)?,
        auth_type: row.get(6)?,
        key_path: row.get(7)?,
        last_connected_at: row.get(8)?,
        jump_host_id: row.get(9)?,
        forward_agent: row.get::<_, i64>(10)? != 0,
        tmux_session: row.get(11)?,
    })
}

const HOST_COLS: &str = "id, label, group_name, hostname, port, username, auth_type, key_path, last_connected_at, jump_host_id, forward_agent, tmux_session";

pub fn list_hosts(conn: &Connection) -> Result<Vec<HostRecord>, String> {
    let mut stmt = conn
        .prepare(&format!("SELECT {HOST_COLS} FROM hosts ORDER BY group_name, label, id"))
        .map_err(|e| format!("查询主机失败: {e}"))?;
    let rows = stmt
        .query_map([], row_to_host)
        .map_err(|e| format!("查询主机失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| format!("读取主机记录失败: {e}"))
}

pub fn get_host(conn: &Connection, id: i64) -> Result<Option<HostRecord>, String> {
    conn.query_row(
        &format!("SELECT {HOST_COLS} FROM hosts WHERE id = ?1"),
        params![id],
        row_to_host,
    )
    .optional()
    .map_err(|e| format!("查询主机失败: {e}"))
}

/// 相同地址经不同跳板机可指向不同主机。
pub fn find_host(
    conn: &Connection,
    hostname: &str,
    port: u16,
    username: &str,
    jump_host_id: Option<i64>,
) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM hosts WHERE hostname = ?1 AND port = ?2 AND username = ?3 AND jump_host_id IS ?4",
        params![hostname, port, username, jump_host_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("查询主机失败: {e}"))
}

/// 记录最近一次连接成功的时间。
pub fn touch_host(conn: &Connection, id: i64) -> Result<(), String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    conn.execute(
        "UPDATE hosts SET last_connected_at = ?2 WHERE id = ?1",
        params![id, now],
    )
    .map_err(|e| format!("更新连接时间失败: {e}"))?;
    Ok(())
}

/// 保存（插入或更新）。返回 id。
pub fn save_host(conn: &Connection, input: &HostInput) -> Result<i64, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let id = match input.id {
        Some(id) => {
            conn.execute(
                "UPDATE hosts SET label=?1, group_name=?2, hostname=?3, port=?4, username=?5, auth_type=?6, key_path=?7, jump_host_id=?8, forward_agent=?9, tmux_session=?10, updated_at=?11 WHERE id=?12",
                params![
                    input.label, input.group_name, input.hostname, input.port,
                    input.username, input.auth_type, input.key_path, input.jump_host_id,
                    if input.forward_agent { 1i64 } else { 0i64 },
                    input.tmux_session.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    now, id
                ],
            )
            .map_err(|e| format!("更新主机失败: {e}"))?;
            id
        }
        None => {
            conn.execute(
                "INSERT INTO hosts (label, group_name, hostname, port, username, auth_type, key_path, jump_host_id, forward_agent, tmux_session, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)",
                params![
                    input.label, input.group_name, input.hostname, input.port,
                    input.username, input.auth_type, input.key_path, input.jump_host_id,
                    if input.forward_agent { 1i64 } else { 0i64 },
                    input.tmux_session.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    now
                ],
            )
            .map_err(|e| format!("新增主机失败: {e}"))?;
            conn.last_insert_rowid()
        }
    };
    Ok(id)
}

/// 删除主机并级联清理其关联的端口转发规则，返回被删除的转发规则 ID 列表。
pub fn delete_host(conn: &Connection, id: i64) -> Result<Vec<i64>, String> {
    let referenced: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM hosts WHERE jump_host_id = ?1 AND id <> ?1)",
        params![id], |row| row.get(0),
    ).map_err(|e| format!("查询跳板机引用失败: {e}"))?;
    if referenced {
        return Err("其他主机仍在使用此跳板机，请先修改关联配置".into());
    }
    let pf_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT id FROM port_forwards WHERE host_id = ?1")
            .map_err(|e| format!("查询关联端口转发失败: {e}"))?;
        let rows = stmt
            .query_map(params![id], |row| row.get::<_, i64>(0))
            .map_err(|e| format!("查询关联端口转发失败: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("读取关联端口转发失败: {e}"))?
    };
    let _ = conn.execute("DELETE FROM port_forwards WHERE host_id = ?1", params![id]);
    conn.execute("DELETE FROM hosts WHERE id = ?1", params![id])
        .map_err(|e| format!("删除主机失败: {e}"))?;
    Ok(pf_ids)
}

/// 查询已记录的服务器公钥指纹。
pub fn known_fingerprint(conn: &Connection, target: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT fingerprint FROM known_hosts WHERE target = ?1",
        params![target],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("读取 known_hosts 失败: {e}"))
}

/// 首次连接时记录服务器公钥指纹（TOFU）。
pub fn record_fingerprint(conn: &Connection, target: &str, fingerprint: &str) -> Result<(), String> {
    let now = now_ts();
    conn.execute(
        "INSERT OR REPLACE INTO known_hosts (target, fingerprint, first_seen) VALUES (?1,?2,?3)",
        params![target, fingerprint, now],
    )
    .map_err(|e| format!("写入 known_hosts 失败: {e}"))?;
    Ok(())
}

pub fn now_ts() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn duplicate_host(conn: &Connection, id: i64) -> Result<i64, String> {
    let h = get_host(conn, id)?.ok_or_else(|| format!("主机 #{id} 不存在"))?;
    let base_label = if h.label.is_empty() {
        format!("{}@{}", h.username, h.hostname)
    } else {
        h.label.clone()
    };
    let input = HostInput {
        id: None,
        label: format!("{base_label} copy"),
        group_name: h.group_name,
        hostname: h.hostname,
        port: h.port,
        username: h.username,
        auth_type: h.auth_type,
        key_path: h.key_path,
        jump_host_id: h.jump_host_id,
        forward_agent: h.forward_agent,
        tmux_session: h.tmux_session,
        secret: None,
    };
    let new_id = save_host(conn, &input)?;
    if let Ok(Some(sec)) = get_secret(conn, id) {
        let _ = set_secret(conn, new_id, &sec);
    }
    Ok(new_id)
}

// ---------- Known Hosts ----------

#[derive(Debug, Clone, Serialize)]
pub struct KnownHostRecord {
    pub target: String,
    pub fingerprint: String,
    pub first_seen: i64,
}

pub fn list_known_hosts(conn: &Connection) -> Result<Vec<KnownHostRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT target, fingerprint, first_seen FROM known_hosts ORDER BY target")
        .map_err(|e| format!("查询 known_hosts 失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(KnownHostRecord {
                target: row.get(0)?,
                fingerprint: row.get(1)?,
                first_seen: row.get(2)?,
            })
        })
        .map_err(|e| format!("查询 known_hosts 失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 known_hosts 失败: {e}"))
}

// ---------- Keychain ----------

#[derive(Debug, Clone, Serialize)]
pub struct KeychainRecord {
    pub id: i64,
    pub label: String,
    pub kind: String,
    pub username: String,
    pub key_path: Option<String>,
    pub has_secret: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KeychainInput {
    pub id: Option<i64>,
    pub label: String,
    pub kind: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
}

pub fn list_keychain(conn: &Connection) -> Result<Vec<KeychainRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT id, label, kind, username, key_path, secret, updated_at FROM keychain ORDER BY label, id")
        .map_err(|e| format!("查询 Keychain 失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let sec: Option<String> = row.get(5)?;
            Ok(KeychainRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                kind: row.get(2)?,
                username: row.get(3)?,
                key_path: row.get(4)?,
                has_secret: sec.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
                updated_at: row.get(6)?,
            })
        })
        .map_err(|e| format!("查询 Keychain 失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 Keychain 失败: {e}"))
}

pub fn save_keychain(conn: &Connection, input: &KeychainInput) -> Result<i64, String> {
    let now = now_ts();
    match input.id {
        Some(id) => {
            if let Some(sec) = input.secret.as_deref() {
                conn.execute(
                    "UPDATE keychain SET label=?1, kind=?2, username=?3, key_path=?4, secret=?5, updated_at=?6 WHERE id=?7",
                    params![input.label, input.kind, input.username, input.key_path, sec, now, id],
                )
                .map_err(|e| format!("更新 Keychain 失败: {e}"))?;
            } else {
                conn.execute(
                    "UPDATE keychain SET label=?1, kind=?2, username=?3, key_path=?4, updated_at=?5 WHERE id=?6",
                    params![input.label, input.kind, input.username, input.key_path, now, id],
                )
                .map_err(|e| format!("更新 Keychain 失败: {e}"))?;
            }
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO keychain (label, kind, username, key_path, secret, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?6)",
                params![input.label, input.kind, input.username, input.key_path, input.secret.as_deref().unwrap_or(""), now],
            )
            .map_err(|e| format!("新增 Keychain 失败: {e}"))?;
            Ok(conn.last_insert_rowid())
        }
    }
}

pub fn delete_keychain(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM keychain WHERE id = ?1", params![id])
        .map_err(|e| format!("删除 Keychain 失败: {e}"))?;
    Ok(())
}

// ---------- Snippets ----------

#[derive(Debug, Clone, Serialize)]
pub struct SnippetRecord {
    pub id: i64,
    pub label: String,
    pub group_name: String,
    pub command: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SnippetInput {
    pub id: Option<i64>,
    pub label: String,
    #[serde(default)]
    pub group_name: String,
    pub command: String,
}

pub fn list_snippets(conn: &Connection) -> Result<Vec<SnippetRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT id, label, group_name, command, updated_at FROM snippets ORDER BY group_name, label, id")
        .map_err(|e| format!("查询 Snippets 失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(SnippetRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                group_name: row.get(2)?,
                command: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })
        .map_err(|e| format!("查询 Snippets 失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 Snippets 失败: {e}"))
}

pub fn save_snippet(conn: &Connection, input: &SnippetInput) -> Result<i64, String> {
    let now = now_ts();
    let group_name = if input.group_name.trim().is_empty() {
        "默认".to_string()
    } else {
        input.group_name.trim().to_string()
    };
    match input.id {
        Some(id) => {
            conn.execute(
                "UPDATE snippets SET label=?1, group_name=?2, command=?3, updated_at=?4 WHERE id=?5",
                params![input.label, group_name, input.command, now, id],
            )
            .map_err(|e| format!("更新 Snippet 失败: {e}"))?;
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO snippets (label, group_name, command, created_at, updated_at) VALUES (?1,?2,?3,?4,?4)",
                params![input.label, group_name, input.command, now],
            )
            .map_err(|e| format!("新增 Snippet 失败: {e}"))?;
            Ok(conn.last_insert_rowid())
        }
    }
}

pub fn delete_snippet(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM snippets WHERE id = ?1", params![id])
        .map_err(|e| format!("删除 Snippet 失败: {e}"))?;
    Ok(())
}

// ---------- Port Forwarding ----------

#[derive(Debug, Clone, Serialize)]
pub struct PortForwardRecord {
    pub id: i64,
    pub label: String,
    pub host_id: i64,
    pub fwd_type: String,
    pub local_host: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PortForwardInput {
    pub id: Option<i64>,
    pub label: String,
    pub host_id: i64,
    #[serde(default)]
    pub fwd_type: String,
    #[serde(default)]
    pub local_host: String,
    pub local_port: u16,
    #[serde(default)]
    pub remote_host: String,
    pub remote_port: u16,
}

pub fn list_port_forwards(conn: &Connection) -> Result<Vec<PortForwardRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT id, label, host_id, fwd_type, local_host, local_port, remote_host, remote_port, created_at FROM port_forwards ORDER BY id DESC")
        .map_err(|e| format!("查询端口转发失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(PortForwardRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                host_id: row.get(2)?,
                fwd_type: row.get(3)?,
                local_host: row.get(4)?,
                local_port: row.get::<_, i64>(5)? as u16,
                remote_host: row.get(6)?,
                remote_port: row.get::<_, i64>(7)? as u16,
                created_at: row.get(8)?,
            })
        })
        .map_err(|e| format!("查询端口转发失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取端口转发失败: {e}"))
}

pub fn get_port_forward(conn: &Connection, id: i64) -> Result<Option<PortForwardRecord>, String> {
    conn.query_row(
        "SELECT id, label, host_id, fwd_type, local_host, local_port, remote_host, remote_port, created_at FROM port_forwards WHERE id = ?1",
        params![id],
        |row| {
            Ok(PortForwardRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                host_id: row.get(2)?,
                fwd_type: row.get(3)?,
                local_host: row.get(4)?,
                local_port: row.get::<_, i64>(5)? as u16,
                remote_host: row.get(6)?,
                remote_port: row.get::<_, i64>(7)? as u16,
                created_at: row.get(8)?,
            })
        },
    )
    .optional()
    .map_err(|e| format!("查询端口转发失败: {e}"))
}

pub fn save_port_forward(conn: &Connection, input: &PortForwardInput) -> Result<i64, String> {
    let fwd_type = if input.fwd_type.trim().is_empty() { "local" } else { input.fwd_type.trim() };
    let local_host = if input.local_host.trim().is_empty() { "127.0.0.1" } else { input.local_host.trim() };
    let remote_host = if input.remote_host.trim().is_empty() { "127.0.0.1" } else { input.remote_host.trim() };
    match input.id {
        Some(id) => {
            conn.execute(
                "UPDATE port_forwards SET label=?1, host_id=?2, fwd_type=?3, local_host=?4, local_port=?5, remote_host=?6, remote_port=?7 WHERE id=?8",
                params![input.label, input.host_id, fwd_type, local_host, input.local_port, remote_host, input.remote_port, id],
            )
            .map_err(|e| format!("更新端口转发失败: {e}"))?;
            Ok(id)
        }
        None => {
            let now = now_ts();
            conn.execute(
                "INSERT INTO port_forwards (label, host_id, fwd_type, local_host, local_port, remote_host, remote_port, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![input.label, input.host_id, fwd_type, local_host, input.local_port, remote_host, input.remote_port, now],
            )
            .map_err(|e| format!("新增端口转发失败: {e}"))?;
            Ok(conn.last_insert_rowid())
        }
    }
}

pub fn delete_port_forward(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM port_forwards WHERE id = ?1", params![id])
        .map_err(|e| format!("删除端口转发失败: {e}"))?;
    Ok(())
}

// ---------- Logs ----------

#[derive(Debug, Clone, Serialize)]
pub struct LogRecord {
    pub id: i64,
    pub ts: i64,
    pub level: String,
    pub target: String,
    pub message: String,
}

pub fn add_log(conn: &Connection, level: &str, target: &str, message: &str) {
    let now = now_ts();
    let _ = conn.execute(
        "INSERT INTO logs (ts, level, target, message) VALUES (?1,?2,?3,?4)",
        params![now, level, target, message],
    );
    // 只保留最近 500 条日志，避免库无限膨胀
    let _ = conn.execute(
        "DELETE FROM logs WHERE id NOT IN (SELECT id FROM logs ORDER BY id DESC LIMIT 500)",
        [],
    );
}

pub fn list_logs(conn: &Connection, limit: i64) -> Result<Vec<LogRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT id, ts, level, target, message FROM logs ORDER BY id DESC LIMIT ?1")
        .map_err(|e| format!("查询日志失败: {e}"))?;
    let rows = stmt
        .query_map(params![limit.max(1).min(500)], |row| {
            Ok(LogRecord {
                id: row.get(0)?,
                ts: row.get(1)?,
                level: row.get(2)?,
                target: row.get(3)?,
                message: row.get(4)?,
            })
        })
        .map_err(|e| format!("查询日志失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取日志失败: {e}"))
}

pub fn clear_logs(conn: &Connection) -> Result<(), String> {
    conn.execute("DELETE FROM logs", [])
        .map_err(|e| format!("清空日志失败: {e}"))?;
    Ok(())
}

// ---------- Settings ----------

pub fn get_all_settings(conn: &Connection) -> Result<std::collections::HashMap<String, String>, String> {
    let mut stmt = conn
        .prepare("SELECT key, value FROM settings")
        .map_err(|e| format!("查询设置失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("查询设置失败: {e}"))?;
    let mut map = std::collections::HashMap::new();
    for row in rows {
        let (k, v) = row.map_err(|e| format!("读取设置失败: {e}"))?;
        map.insert(k, v);
    }
    Ok(map)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("保存设置失败: {e}"))?;
    Ok(())
}

// ---------- Groups ----------

pub fn list_groups(conn: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM groups
             UNION
             SELECT DISTINCT group_name FROM hosts WHERE group_name <> ''
             ORDER BY 1",
        )
        .map_err(|e| format!("查询分组失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("查询分组失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取分组失败: {e}"))
}

pub fn create_group(conn: &Connection, name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("分组名不能为空".to_string());
    }
    let now = now_ts();
    conn.execute(
        "INSERT OR IGNORE INTO groups (name, created_at) VALUES (?1, ?2)",
        params![trimmed, now],
    )
    .map_err(|e| format!("创建分组失败: {e}"))?;
    Ok(())
}

pub fn rename_group(conn: &Connection, old_name: &str, new_name: &str) -> Result<(), String> {
    let new_trimmed = new_name.trim();
    if new_trimmed.is_empty() {
        return Err("新分组名不能为空".to_string());
    }
    conn.execute(
        "UPDATE OR REPLACE groups SET name = ?1 WHERE name = ?2",
        params![new_trimmed, old_name],
    )
    .map_err(|e| format!("重命名分组失败: {e}"))?;
    conn.execute(
        "INSERT OR IGNORE INTO groups (name, created_at) VALUES (?1, ?2)",
        params![new_trimmed, now_ts()],
    )
    .map_err(|e| format!("更新分组失败: {e}"))?;
    conn.execute(
        "UPDATE hosts SET group_name = ?1 WHERE group_name = ?2",
        params![new_trimmed, old_name],
    )
    .map_err(|e| format!("更新主机分组失败: {e}"))?;
    Ok(())
}

pub fn delete_group(conn: &Connection, name: &str) -> Result<(), String> {
    conn.execute("DELETE FROM groups WHERE name = ?1", params![name])
        .map_err(|e| format!("删除分组失败: {e}"))?;
    conn.execute(
        "UPDATE hosts SET group_name = '默认' WHERE group_name = ?1",
        params![name],
    )
    .map_err(|e| format!("迁移分组主机失败: {e}"))?;
    Ok(())
}
