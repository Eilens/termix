use russh::client::{ChannelOpenHandle, Config, Handle, KeyboardInteractiveAuthResponse, Msg};
use russh::keys::agent::client::AgentClient;
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::Channel;
use serde::{Deserialize, Serialize};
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
    allow_agent_forward: bool,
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
        Self::with_options(db, host, port, key_error, progress, remote_forwards, false)
    }

    pub fn with_options(
        db: SharedDb,
        host: &str,
        port: u16,
        key_error: Arc<Mutex<Option<String>>>,
        progress: Option<ProgressCb>,
        remote_forwards: RemoteForwardMap,
        allow_agent_forward: bool,
    ) -> Self {
        Self {
            db,
            target: format!("{host}:{port}"),
            key_error,
            progress,
            remote_forwards,
            allow_agent_forward,
        }
    }
}

#[cfg(target_os = "windows")]
async fn open_local_agent_stream() -> Result<tokio::net::windows::named_pipe::NamedPipeClient, String> {
    const PIPE_PATH: &str = r"\\.\pipe\openssh-ssh-agent";
    const ERROR_PIPE_BUSY: i32 = 231;
    for _ in 0..20 {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(PIPE_PATH) {
            Ok(client) => return Ok(client),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(format!("无法打开 OpenSSH Agent 管道 ({PIPE_PATH}): {e}")),
        }
    }
    Err("OpenSSH Agent 管道繁忙，请稍后重试".into())
}

#[cfg(not(target_os = "windows"))]
async fn open_local_agent_stream() -> Result<tokio::net::UnixStream, String> {
    let sock = std::env::var("SSH_AUTH_SOCK")
        .map_err(|_| "未设置 SSH_AUTH_SOCK 环境变量".to_string())?;
    tokio::net::UnixStream::connect(&sock)
        .await
        .map_err(|e| format!("无法连接 SSH Agent ({sock}): {e}"))
}

/// 校验并规范化可选的远程 `tmux` 会话名（仅允许 `[A-Za-z0-9._-]{1,64}`，杜绝命令注入）。
pub fn sanitize_tmux_session_name(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.len() > 64 {
        return Err("tmux 会话名长度不能超过 64 个字符".into());
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err("tmux 会话名仅允许字母、数字、点(.)、下划线(_)和短横线(-)".into());
    }
    Ok(Some(trimmed.to_string()))
}

/// 生成安全的前导空格 POSIX sh 自动接入命令（远端未安装 tmux 时平滑回退到默认 shell）。
pub fn build_tmux_attach_command(session_name: &str) -> Result<String, String> {
    let safe = sanitize_tmux_session_name(Some(session_name))?
        .ok_or_else(|| "tmux 会话名不能为空".to_string())?;
    Ok(format!(
        " command -v tmux >/dev/null 2>&1 && exec tmux new-session -A -s '{safe}' || echo '[Termix] tmux not found, continuing with default shell'\n"
    ))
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

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        if !self.allow_agent_forward {
            let _ = reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        match open_local_agent_stream().await {
            Ok(mut local_stream) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut ssh_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut local_stream, &mut ssh_stream).await;
                });
            }
            Err(msg) => {
                emit_progress(
                    &self.progress,
                    "auth",
                    "warn",
                    &format!("Agent 转发通道被拒绝: {msg}"),
                );
                let _ = reply
                    .reject(russh::ChannelOpenFailure::ConnectFailed)
                    .await;
            }
        }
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
    Agent,
    KeyboardInteractive,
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
            Auth::Agent => f.write_str("Auth::Agent"),
            Auth::KeyboardInteractive => f.write_str("Auth::KeyboardInteractive"),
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
            Auth::Key { passphrase: None, .. } | Auth::Agent | Auth::KeyboardInteractive => {}
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthPromptItem {
    pub prompt: String,
    pub echo: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthPromptRequest {
    pub request_id: String,
    pub conn_id: String,
    pub name: String,
    pub instructions: String,
    pub prompts: Vec<AuthPromptItem>,
}

/// 交互式/MFA 质询回调：收到服务器 prompts 后返回用户填写的应答（取消或超时返回 `None`）。
pub type AuthPromptCb = Arc<
    dyn Fn(
            String,
            String,
            Vec<AuthPromptItem>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<String>>> + Send>>
        + Send
        + Sync,
>;

async fn authenticate_via_keyboard_interactive(
    handle: &mut Handle<ClientHandler>,
    username: &str,
    auth_prompt: &Option<AuthPromptCb>,
    progress: &Option<ProgressCb>,
) -> Result<bool, String> {
    const MAX_KI_ROUNDS: usize = 8;
    let Some(prompt_cb) = auth_prompt.as_ref() else {
        return Err("当前连接不支持交互式 / MFA 弹窗认证".into());
    };
    emit_progress(
        progress,
        "auth",
        "info",
        &format!("正在发起交互式 / MFA 认证（用户: {username}）…"),
    );
    let mut resp = handle
        .authenticate_keyboard_interactive_start(username, None)
        .await
        .map_err(|e| format!("交互式认证启动失败: {e}"))?;

    for _round in 0..MAX_KI_ROUNDS {
        match resp {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods,
                partial_success,
            } => {
                if partial_success {
                    emit_progress(
                        progress,
                        "auth",
                        "warn",
                        &format!("部分认证已通过，但仍需后续认证方式: {remaining_methods:?}"),
                    );
                }
                return Ok(false);
            }
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                if prompts.is_empty() {
                    if !instructions.trim().is_empty() {
                        emit_progress(progress, "auth", "info", instructions.trim());
                    }
                    resp = handle
                        .authenticate_keyboard_interactive_respond(Vec::new())
                        .await
                        .map_err(|e| format!("交互式认证应答失败: {e}"))?;
                    continue;
                }
                emit_progress(
                    progress,
                    "auth",
                    "info",
                    &format!(
                        "等待用户输入交互式认证信息（{} 项）…",
                        prompts.len()
                    ),
                );
                let items: Vec<AuthPromptItem> = prompts
                    .into_iter()
                    .map(|p| AuthPromptItem {
                        prompt: p.prompt,
                        echo: p.echo,
                    })
                    .collect();
                let expected = items.len();
                let answers = prompt_cb(name, instructions, items)
                    .await
                    .ok_or_else(|| "已取消或超时未完成交互式 / MFA 认证".to_string())?;
                if answers.len() != expected {
                    return Err("交互式认证应答数量与提示项不匹配".into());
                }
                resp = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| format!("交互式认证应答失败: {e}"))?;
            }
        }
    }
    Err("交互式认证轮次超过上限，已中止连接".into())
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentKeyInfo {
    pub fingerprint: String,
    pub comment: String,
    pub algorithm: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    pub available: bool,
    pub source: String,
    pub keys: Vec<AgentKeyInfo>,
    pub error: Option<String>,
}

#[derive(Debug)]
enum AgentSignerError {
    SendError,
    Agent(String),
}

impl std::fmt::Display for AgentSignerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AgentSignerError::SendError => f.write_str("SSH 通道已关闭"),
            AgentSignerError::Agent(msg) => f.write_str(msg),
        }
    }
}

impl From<russh::SendError> for AgentSignerError {
    fn from(_: russh::SendError) -> Self {
        AgentSignerError::SendError
    }
}

struct AgentSigner<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static>(
    AgentClient<S>,
);

impl<S> russh::Signer for AgentSigner<S>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    type Error = AgentSignerError;

    fn auth_sign(
        &mut self,
        key: &russh::keys::agent::AgentIdentity,
        hash_alg: Option<HashAlg>,
        to_sign: Vec<u8>,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        let agent = &mut self.0;
        let key_clone = key.clone();
        async move {
            agent
                .sign_request(&key_clone, hash_alg, to_sign)
                .await
                .map_err(|e| AgentSignerError::Agent(format!("SSH Agent 签名失败: {e}")))
        }
    }
}

pub async fn try_auth_with_agent<S>(
    handle: &mut Handle<ClientHandler>,
    username: &str,
    source: &str,
    agent: AgentClient<S>,
    progress: &Option<ProgressCb>,
) -> Result<(bool, usize), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut signer = AgentSigner(agent);
    let identities = signer
        .0
        .request_identities()
        .await
        .map_err(|e| format!("读取 {source} 密钥列表失败: {e}"))?;
    if identities.is_empty() {
        return Ok((false, 0));
    }
    emit_progress(
        progress,
        "auth",
        "info",
        &format!("已连接 {source}（{} 把密钥），正在逐一尝试认证…", identities.len()),
    );
    for id in &identities {
        let pk = id.public_key().into_owned();
        let hash_alg = match pk.algorithm() {
            russh::keys::Algorithm::Rsa { .. } => Some(HashAlg::Sha512),
            _ => None,
        };
        let fp = pk.fingerprint(HashAlg::Sha256).to_string();
        match handle
            .authenticate_publickey_with(username, pk, hash_alg, &mut signer)
            .await
        {
            Ok(res) if res.success() => {
                emit_progress(progress, "auth", "ok", &format!("{source} 密钥认证通过 ({fp})"));
                return Ok((true, identities.len()));
            }
            Ok(_) => continue,
            Err(e) => {
                emit_progress(progress, "auth", "warn", &format!("密钥 {fp} 认证失败: {e}"));
                continue;
            }
        }
    }
    Ok((false, identities.len()))
}

async fn authenticate_via_agent(
    handle: &mut Handle<ClientHandler>,
    username: &str,
    progress: &Option<ProgressCb>,
) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(agent) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            let (ok, count) =
                try_auth_with_agent(handle, username, "OpenSSH Agent", agent, progress).await?;
            if ok {
                return Ok(true);
            }
            if count == 0 {
                return Err("OpenSSH Agent 正在运行，但未加载任何密钥（请先执行 ssh-add）".into());
            }
            return Err("OpenSSH Agent 中的密钥均未被服务器接受".into());
        }
        if let Ok(agent) = AgentClient::connect_pageant().await {
            let (ok, count) =
                try_auth_with_agent(handle, username, "Pageant", agent, progress).await?;
            if ok {
                return Ok(true);
            }
            if count == 0 {
                return Err("Pageant 正在运行，但未加载任何密钥".into());
            }
            return Err("Pageant 中的密钥均未被服务器接受".into());
        }
        Err("未检测到运行中的 SSH Agent（请启动 OpenSSH Authentication Agent 服务、1Password 或 Pageant）".into())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let agent = AgentClient::connect_env()
            .await
            .map_err(|e| format!("无法连接 SSH Agent（请检查 SSH_AUTH_SOCK）: {e}"))?;
        let (ok, count) =
            try_auth_with_agent(handle, username, "SSH Agent", agent, progress).await?;
        if ok {
            return Ok(true);
        }
        if count == 0 {
            return Err("SSH Agent 正在运行，但未加载任何密钥（请先执行 ssh-add）".into());
        }
        Err("SSH Agent 中的密钥均未被服务器接受".into())
    }
}

pub async fn list_agent_keys<S>(source: &str, mut agent: AgentClient<S>) -> AgentStatus
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    match agent.request_identities().await {
        Ok(ids) => AgentStatus {
            available: true,
            source: source.to_string(),
            keys: ids
                .into_iter()
                .map(|id| {
                    let pk = id.public_key();
                    AgentKeyInfo {
                        fingerprint: pk.fingerprint(HashAlg::Sha256).to_string(),
                        comment: id.comment().to_string(),
                        algorithm: pk.algorithm().to_string(),
                    }
                })
                .collect(),
            error: None,
        },
        Err(e) => AgentStatus {
            available: false,
            source: source.to_string(),
            keys: Vec::new(),
            error: Some(format!("读取密钥列表失败: {e}")),
        },
    }
}

/// 探测本机 SSH Agent 可用状态及已加载公钥指纹（不接触任何私钥）。
pub async fn probe_ssh_agent() -> AgentStatus {
    #[cfg(target_os = "windows")]
    {
        if let Ok(agent) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            return list_agent_keys("OpenSSH Agent", agent).await;
        }
        if let Ok(agent) = AgentClient::connect_pageant().await {
            return list_agent_keys("Pageant", agent).await;
        }
        AgentStatus {
            available: false,
            source: String::new(),
            keys: Vec::new(),
            error: Some("未检测到运行中的 SSH Agent（OpenSSH Agent / 1Password / Pageant）".into()),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        match AgentClient::connect_env().await {
            Ok(agent) => list_agent_keys("SSH Agent", agent).await,
            Err(e) => AgentStatus {
                available: false,
                source: String::new(),
                keys: Vec::new(),
                error: Some(format!("未检测到 SSH Agent: {e}")),
            },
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
        Self::connect_over_stream_with_options(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            t_tcp,
            Arc::new(Mutex::new(HashMap::new())),
            false,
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
        Self::connect_over_stream_with_options(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            t_tcp,
            remote_forwards,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_over_stream_with_options<S>(
        db: SharedDb,
        stream: S,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        t_tcp: u128,
        remote_forwards: RemoteForwardMap,
        allow_agent_forward: bool,
    ) -> Result<Handle<ClientHandler>, String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        Self::connect_over_stream_with_all(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            t_tcp,
            remote_forwards,
            allow_agent_forward,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_over_stream_with_all<S>(
        db: SharedDb,
        stream: S,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        t_tcp: u128,
        remote_forwards: RemoteForwardMap,
        allow_agent_forward: bool,
        auth_prompt: Option<AuthPromptCb>,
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
        let handler = ClientHandler::with_options(
            db.clone(),
            host,
            port,
            key_error.clone(),
            progress.clone(),
            remote_forwards,
            allow_agent_forward,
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

        let auth_ok = match auth {
            Auth::Password { password } => {
                emit_progress(&progress, "auth", "info", &format!("正在使用密码认证（用户: {username}）…"));
                handle
                    .authenticate_password(username, password)
                    .await
                    .map_err(|e| format!("认证过程失败: {e}"))?
                    .success()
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
                handle
                    .authenticate_publickey(username, key)
                    .await
                    .map_err(|e| format!("认证过程失败: {e}"))?
                    .success()
            }
            Auth::Agent => authenticate_via_agent(&mut handle, username, &progress).await?,
            Auth::KeyboardInteractive => {
                authenticate_via_keyboard_interactive(&mut handle, username, &auth_prompt, &progress)
                    .await?
            }
        };

        if !auth_ok {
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
        Self::connect_raw_with_options(db, host, port, username, auth, progress, false).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_raw_with_options(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        allow_agent_forward: bool,
    ) -> Result<Handle<ClientHandler>, String> {
        Self::connect_raw_with_all(db, host, port, username, auth, progress, allow_agent_forward, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_raw_with_all(
        db: SharedDb,
        host: &str,
        port: u16,
        username: &str,
        auth: &Auth,
        progress: Option<ProgressCb>,
        allow_agent_forward: bool,
        auth_prompt: Option<AuthPromptCb>,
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

        Self::connect_over_stream_with_all(
            db,
            stream,
            host,
            port,
            username,
            auth,
            progress,
            t_tcp,
            Arc::new(Mutex::new(HashMap::new())),
            allow_agent_forward,
            auth_prompt,
        )
        .await
    }

    /// 在已认证的 SSH Handle 上打开交互式 PTY shell。
    pub async fn open_pty_on_handle(
        handle: Handle<ClientHandler>,
        progress: Option<ProgressCb>,
    ) -> Result<Self, String> {
        Self::open_pty_on_handle_with_agent(handle, progress, false).await
    }

    /// 在已认证的 SSH Handle 上打开交互式 PTY shell，按需请求 Agent 转发（`-A`）。
    pub async fn open_pty_on_handle_with_agent(
        handle: Handle<ClientHandler>,
        progress: Option<ProgressCb>,
        forward_agent: bool,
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
        if forward_agent {
            emit_progress(&progress, "pty", "info", "正在请求 SSH Agent 转发 (-A) …");
            match channel.agent_forward(true).await {
                Ok(()) => emit_progress(&progress, "pty", "ok", "已启用 SSH Agent 转发 (-A)"),
                Err(e) => emit_progress(&progress, "pty", "warn", &format!("Agent 转发请求失败: {e}")),
            }
        }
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

        let agent = Auth::Agent;
        assert_eq!(format!("{agent:?}"), "Auth::Agent");
        let ki = Auth::KeyboardInteractive;
        assert_eq!(format!("{ki:?}"), "Auth::KeyboardInteractive");
    }

    #[test]
    fn auth_agent_serde_roundtrip() {
        let parsed: Auth = serde_json::from_str(r#"{"type":"agent"}"#).expect("deserialize agent");
        assert!(matches!(parsed, Auth::Agent));
        let ki: Auth = serde_json::from_str(r#"{"type":"keyboard_interactive"}"#)
            .expect("deserialize keyboard_interactive");
        assert!(matches!(ki, Auth::KeyboardInteractive));
    }

    #[test]
    fn agent_forward_defaults_to_disabled() {
        let db = Arc::new(Mutex::new(crate::db::init(std::path::Path::new(":memory:")).unwrap()));
        let key_err = Arc::new(Mutex::new(None));
        let default_h = ClientHandler::new(db.clone(), "127.0.0.1", 22, key_err.clone());
        assert!(!default_h.allow_agent_forward);
        let enabled_h = ClientHandler::with_options(
            db,
            "127.0.0.1",
            22,
            key_err,
            None,
            Arc::new(Mutex::new(HashMap::new())),
            true,
        );
        assert!(enabled_h.allow_agent_forward);
    }

    #[test]
    fn tmux_session_name_validation_blocks_injection() {
        assert_eq!(sanitize_tmux_session_name(None).unwrap(), None);
        assert_eq!(sanitize_tmux_session_name(Some("   ")).unwrap(), None);
        assert_eq!(
            sanitize_tmux_session_name(Some(" prod_main-1.0 ")).unwrap().as_deref(),
            Some("prod_main-1.0")
        );
        let cmd = build_tmux_attach_command("main").unwrap();
        assert!(cmd.starts_with(' '));
        assert!(cmd.contains("exec tmux new-session -A -s 'main'"));
        assert!(cmd.contains("command -v tmux"));

        for bad in ["main; rm -rf /", "a'b", "a b", "../x", "$(id)", &("a".repeat(65))] {
            assert!(
                sanitize_tmux_session_name(Some(bad)).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }
}
