use russh::client::{ChannelOpenHandle, Config, Handle, Msg};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::Channel;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type SharedDb = Arc<Mutex<rusqlite::Connection>>;
/// 远程端口转发映射：`remote_port -> "local_host:local_port"`。
pub type RemoteForwardMap = Arc<Mutex<HashMap<u32, String>>>;

/// 连接进度回调：`(stage, level, message)`。
/// `stage`: `"tcp" | "kex" | "hostkey" | "auth" | "pty" | "done" | "error"`
/// `level`: `"info" | "ok" | "warn" | "error"`
pub type ProgressCb = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

fn lock_or_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn emit_progress(cb: &Option<ProgressCb>, stage: &str, level: &str, msg: &str) {
    if let Some(f) = cb {
        f(stage, level, msg);
    }
}

/// SSH 客户端 Handler。
///
/// M2 起启用 known_hosts 校验（TOFU 模式）：
/// - 首次连接：自动信任并记录该服务器的公钥指纹；
/// - 再次连接：指纹一致则放行；
/// - 指纹变化：拒绝连接（防中间人），错误信息通过 `key_error` 带回。
pub struct ClientHandler {
    db: SharedDb,
    target: String, // 'host:port'
    key_error: Arc<Mutex<Option<String>>>,
    progress: Option<ProgressCb>,
    remote_forwards: RemoteForwardMap,
}

impl ClientHandler {
    pub fn new(db: SharedDb, host: &str, port: u16, key_error: Arc<Mutex<Option<String>>>) -> Self {
        Self::with_progress(db, host, port, key_error, None)
    }

    pub fn with_progress(
        db: SharedDb,
        host: &str,
        port: u16,
        key_error: Arc<Mutex<Option<String>>>,
        progress: Option<ProgressCb>,
    ) -> Self {
        Self::with_remote_forwards(
            db,
            host,
            port,
            key_error,
            progress,
            Arc::new(Mutex::new(HashMap::new())),
        )
    }

    pub fn with_remote_forwards(
        db: SharedDb,
        host: &str,
        port: u16,
        key_error: Arc<Mutex<Option<String>>>,
        progress: Option<ProgressCb>,
        remote_forwards: RemoteForwardMap,
    ) -> Self {
        Self {
            db,
            target: format!("{host}:{port}"),
            key_error,
            progress,
            remote_forwards,
        }
    }
}

/// 展开路径开头的 `~` / `~/` / `~\` 为当前用户主目录（兼容 macOS/Linux/Windows）。
pub fn expand_tilde(path: &str) -> std::path::PathBuf {
    let trimmed = path.trim();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if trimmed == "~" {
        if let Some(h) = home {
            return std::path::PathBuf::from(h);
        }
    } else if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        if let Some(h) = home {
            return std::path::PathBuf::from(h).join(rest);
        }
    }
    std::path::PathBuf::from(trimmed)
}

fn fingerprint_of(key: &russh::keys::PublicKey) -> String {
    key.fingerprint(russh::keys::HashAlg::Sha256).to_string()
}

impl russh::client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let pk = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key,
            _ => {
                let msg = "服务器使用证书公钥，当前版本暂不支持校验".to_string();
                emit_progress(&self.progress, "hostkey", "error", &msg);
                *lock_or_recover(&self.key_error) = Some(msg);
                return Ok(false);
            }
        };
        let fp = fingerprint_of(pk);
        emit_progress(
            &self.progress,
            "hostkey",
            "info",
            &format!("正在校验服务器公钥指纹 {fp} …"),
        );

        let known = {
            let conn = match self.db.lock() {
                Ok(c) => c,
                Err(_) => {
                    let msg = "内部错误：数据库被锁定".to_string();
                    emit_progress(&self.progress, "hostkey", "error", &msg);
                    *lock_or_recover(&self.key_error) = Some(msg);
                    return Ok(false);
                }
            };
            crate::db::known_fingerprint(&conn, &self.target)
        };
        match known {
            Ok(Some(existing)) if existing == fp => {
                emit_progress(
                    &self.progress,
                    "hostkey",
                    "ok",
                    &format!("主机指纹校验通过 ({fp})"),
                );
                Ok(true) // 与上次一致，放行
            }
            Ok(Some(existing)) => {
                // 指纹变化：可能是重装系统，也可能是中间人攻击，一律拒绝
                let msg = format!(
                    "⚠ 服务器公钥指纹发生变化，已拒绝连接（防中间人）。\n原指纹 {existing}\n新指纹 {fp}\n如确认服务器确实换过密钥，请删除 known_hosts 后重连。"
                );
                emit_progress(&self.progress, "hostkey", "error", &msg);
                *lock_or_recover(&self.key_error) = Some(msg);
                Ok(false)
            }
            Ok(None) => {
                // 首次连接：TOFU 记录
                let recorded = self
                    .db
                    .lock()
                    .ok()
                    .and_then(|c| crate::db::record_fingerprint(&c, &self.target, &fp).ok());
                if recorded.is_none() {
                    let msg = format!("记录服务器公钥指纹失败（{fp}），已拒绝连接");
                    emit_progress(&self.progress, "hostkey", "error", &msg);
                    *lock_or_recover(&self.key_error) = Some(msg);
                    return Ok(false);
                }
                emit_progress(
                    &self.progress,
                    "hostkey",
                    "ok",
                    &format!("首次连接（TOFU），已信任并记录指纹 {fp}"),
                );
                Ok(true)
            }
            Err(e) => {
                let msg = format!("校验服务器公钥时出错: {e}");
                emit_progress(&self.progress, "hostkey", "error", &msg);
                *lock_or_recover(&self.key_error) = Some(msg);
                Ok(false)
            }
        }
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let target = {
            let map = lock_or_recover(&self.remote_forwards);
            map.get(&connected_port).cloned()
        };
        let Some(local_addr) = target else {
            let _ = reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            if let Ok(mut tcp) = tokio::net::TcpStream::connect(&local_addr).await {
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
            }
        });
        Ok(())
    }
}

/// 前端传入的认证方式（serde 内部标签枚举）。
/// 手写 `Debug` 脱敏凭据，并在 `Drop` 时 volatile 清零内存中的密码/口令。
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Auth {
    Password { password: String },
    Key { key_path: String, passphrase: Option<String> },
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Auth::Password { .. } => f.debug_struct("Auth::Password").field("password", &"****").finish(),
            Auth::Key { key_path, passphrase } => f
                .debug_struct("Auth::Key")
                .field("key_path", key_path)
                .field("passphrase", &passphrase.as_ref().map(|_| "****"))
                .finish(),
        }
    }
}

fn zeroize_string(s: &mut String) {
    // SAFETY: 通过 volatile 写入清零底层 UTF-8 字节缓冲区，避免编译器优化消除。
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

impl Drop for Auth {
    fn drop(&mut self) {
        match self {
            Auth::Password { password } => zeroize_string(password),
            Auth::Key { passphrase: Some(p), .. } => zeroize_string(p),
            Auth::Key { passphrase: None, .. } => {}
        }
    }
}

/// 前端 → Rust 的通道指令（写入数据 / 调整窗口）。
#[derive(Debug, Clone)]
pub enum SessionMsg {
    Write(Vec<u8>),
    Resize { cols: u32, rows: u32 },
}

pub struct SshSession {
    #[allow(dead_code)]
    pub handle: Handle<ClientHandler>,
    pub channel: Option<Channel<Msg>>,
}

impl SshSession {
    /// 建立并认证 SSH Handle（不打开 PTY shell），供终端 / 端口转发 / 文件浏览共用。
    pub async fn connect_raw(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
    ) -> Result<Handle<ClientHandler>, String> {
        Self::connect_raw_with_progress(db, host, port, username, auth, None).await
    }

    /// 在任意异步字节流（直连 `TcpStream` 或跳板机 `ChannelStream`）上完成 SSH 握手与认证。
    pub async fn connect_over_stream<S>(
        db: SharedDb,
        stream: S,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        t_tcp: u128,
    ) -> Result<Handle<ClientHandler>, String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        Self::connect_over_stream_with_rf(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            t_tcp,
            Arc::new(Mutex::new(HashMap::new())),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_over_stream_with_rf<S>(
        db: SharedDb,
        stream: S,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        t_tcp: u128,
        remote_forwards: RemoteForwardMap,
    ) -> Result<Handle<ClientHandler>, String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let t0 = std::time::Instant::now();
        let config = Config {
            inactivity_timeout: Some(Duration::from_secs(600)),
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 3,
            nodelay: true,
            ..Config::default()
        };
        let key_error = Arc::new(Mutex::new(None));
        let handler = ClientHandler::with_remote_forwards(
            db.clone(),
            host,
            port,
            key_error.clone(),
            progress.clone(),
            remote_forwards,
        );

        emit_progress(&progress, "kex", "info", "正在进行 SSH 协议握手与密钥协商…");
        let mut handle = match tokio::time::timeout(
            Duration::from_secs(15),
            russh::client::connect_stream(Arc::new(config), stream, handler),
        )
        .await
        {
            Ok(Ok(h)) => h,
            Ok(Err(e)) => {
                if let Some(msg) = lock_or_recover(&key_error).take() {
                    return Err(msg);
                }
                return Err(format!("SSH 握手失败: {e}"));
            }
            Err(_) => return Err("SSH 握手超时（15s）".to_string()),
        };
        let t_kex = t0.elapsed().as_millis();
        emit_progress(&progress, "kex", "ok", &format!("SSH 握手完成 ({t_kex}ms)"));

        let auth_result = match auth {
            Auth::Password { password } => {
                emit_progress(&progress, "auth", "info", &format!("正在使用密码认证（用户: {username}）…"));
                handle.authenticate_password(username, password).await
            }
            Auth::Key { key_path, passphrase } => {
                let resolved_path = expand_tilde(key_path);
                emit_progress(
                    &progress,
                    "auth",
                    "info",
                    &format!("正在读取私钥 {} …", resolved_path.display()),
                );
                let contents = std::fs::read(&resolved_path)
                    .map_err(|e| format!("读取私钥失败 ({}): {e}", resolved_path.display()))?;
                let text = std::str::from_utf8(&contents)
                    .map_err(|_| "私钥文件不是有效的 UTF-8 文本".to_string())?;
                let mut key: PrivateKey = text
                    .parse()
                    .map_err(|e| format!("解析私钥失败: {e}"))?;
                if key.is_encrypted() {
                    emit_progress(&progress, "auth", "info", "检测到加密私钥，正在解密…");
                    let passphrase = passphrase.clone().unwrap_or_default();
                    key = key
                        .decrypt(passphrase.as_bytes())
                        .map_err(|e| format!("私钥解密失败: {e}"))?;
                }
                emit_progress(&progress, "auth", "info", &format!("正在使用公钥认证（用户: {username}）…"));
                let key = PrivateKeyWithHashAlg::new(
                    Arc::new(key),
                    Some(russh::keys::HashAlg::Sha256),
                );
                handle.authenticate_publickey(username, key).await
            }
        }
        .map_err(|e| format!("认证过程失败: {e}"))?;

        if !auth_result.success() {
            return Err("认证被服务器拒绝（用户名或凭据错误）".to_string());
        }
        let t_auth = t0.elapsed().as_millis().saturating_sub(t_kex);
        let timing = format!("耗时明细: TCP {t_tcp}ms · KEX {t_kex}ms · Auth {t_auth}ms");
        emit_progress(&progress, "auth", "ok", &format!("身份认证成功 ({t_auth}ms)"));
        if let Ok(conn) = db.lock() {
            crate::db::add_log(
                &conn,
                "info",
                &format!("{username}@{host}:{port}"),
                &timing,
            );
        }

        Ok(handle)
    }

    /// 带实时进度回调的 `connect_raw`（TCP 直连）。
    pub async fn connect_raw_with_progress(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
    ) -> Result<Handle<ClientHandler>, String> {
        let t0 = std::time::Instant::now();
        // 显式使用 TCP_NODELAY + 10s 连接超时，避免 IPv6/Nagle/死地址拖慢握手
        let addr = format!("{host}:{port}");
        emit_progress(&progress, "tcp", "info", &format!("正在建立 TCP 连接到 {addr} …"));
        let stream = match tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::TcpStream::connect(&addr),
        )
        .await
        {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return Err(format!("TCP 连接 {addr} 失败: {e}")),
            Err(_) => return Err(format!("TCP 连接 {addr} 超时（10s）")),
        };
        let _ = stream.set_nodelay(true);
        let peer = stream.peer_addr().map(|p| p.to_string()).unwrap_or_else(|_| addr.clone());
        let t_tcp = t0.elapsed().as_millis();
        emit_progress(&progress, "tcp", "ok", &format!("TCP 已连接 {peer} ({t_tcp}ms)"));

        Self::connect_over_stream(db, stream, host, port, username, auth, progress, t_tcp).await
    }

    /// 在已认证的 SSH Handle 上打开交互式 PTY shell。
    pub async fn open_pty_on_handle(
        handle: Handle<ClientHandler>,
        progress: Option<ProgressCb>,
    ) -> Result<Self, String> {
        emit_progress(&progress, "pty", "info", "正在打开 SSH 会话通道…");
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| format!("打开会话通道失败: {e}"))?;
        emit_progress(&progress, "pty", "info", "正在请求 PTY (xterm-256color) …");
        channel
            .request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
            .await
            .map_err(|e| format!("请求 PTY 失败: {e}"))?;
        emit_progress(&progress, "pty", "info", "正在启动交互式 shell …");
        channel
            .request_shell(true)
            .await
            .map_err(|e| format!("请求 shell 失败: {e}"))?;
        emit_progress(&progress, "done", "ok", "终端会话已建立，正在进入交互界面");

        Ok(Self { handle, channel: Some(channel) })
    }

    /// TCP 连接 → SSH 握手（含 known_hosts 校验）→ 认证 → 打开 PTY shell 通道。
    pub async fn connect(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
    ) -> Result<Self, String> {
        Self::connect_with_progress(db, host, port, username, auth, None).await
    }

    /// 带实时进度回调的 `connect`。
    pub async fn connect_with_progress(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
    ) -> Result<Self, String> {
        let handle = Self::connect_raw_with_progress(db, host, port, username, auth, progress.clone()).await?;

        emit_progress(&progress, "pty", "info", "正在打开 SSH 会话通道…");
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| format!("打开会话通道失败: {e}"))?;
        emit_progress(&progress, "pty", "info", "正在请求 PTY (xterm-256color) …");
        channel
            .request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
            .await
            .map_err(|e| format!("请求 PTY 失败: {e}"))?;
        emit_progress(&progress, "pty", "info", "正在启动交互式 shell …");
        channel
            .request_shell(true)
            .await
            .map_err(|e| format!("请求 shell 失败: {e}"))?;
        emit_progress(&progress, "done", "ok", "终端会话已建立，正在进入交互界面");

        Ok(Self { handle, channel: Some(channel) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_tilde_resolves_home_prefix() {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from)
            .expect("expected HOME or USERPROFILE to be set");
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde("~/.ssh/id_ed25519"), home.join(".ssh/id_ed25519"));
        assert_eq!(expand_tilde("~\\.ssh\\id_ed25519"), home.join(".ssh\\id_ed25519"));
        assert_eq!(
            expand_tilde("/abs/path/id_ed25519"),
            std::path::PathBuf::from("/abs/path/id_ed25519")
        );
    }

    #[test]
    fn auth_debug_redacts_secrets() {
        let a = Auth::Password { password: "super_secret_pw".into() };
        let dbg = format!("{a:?}");
        assert!(!dbg.contains("super_secret_pw"));
        assert!(dbg.contains("****"));

        let k = Auth::Key { key_path: "/k".into(), passphrase: Some("key_pass_99".into()) };
        let kdbg = format!("{k:?}");
        assert!(!kdbg.contains("key_pass_99"));
        assert!(kdbg.contains("****"));
    }
}
