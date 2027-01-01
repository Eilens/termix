pub mod bastion;
pub mod db;
pub mod extras;
pub mod ssh;
pub mod term_log;
pub mod updater;
pub mod vault;
pub mod zmodem;

use base64::Engine;
use russh::ChannelMsg;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex as TokioMutex, mpsc};

use ssh::{Auth, SshSession};
use extras::load_host_auth as load_saved_auth;
type WeakSshHandle = std::sync::Weak<russh::client::Handle<ssh::ClientHandler>>;

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 共享状态：SQL 数据库（主机簿 + known_hosts + 凭据）。
struct DbState(ssh::SharedDb);

/// 会话表：id → 写入通道 sender。
#[derive(Clone)]
struct SessionStore(Arc<TokioMutex<HashMap<String, mpsc::Sender<ssh::SessionMsg>>>>);

/// 会话就绪信号：避免前端还未挂上 `ssh-data-{id}` 监听时后端就发出了首屏 MOTD/提示符。
#[derive(Clone)]
struct SessionReadyStore(Arc<TokioMutex<HashMap<String, Arc<tokio::sync::Notify>>>>);

/// 监控复用当前终端的连接。弱引用不会延长 SSH 会话生命周期。
#[derive(Clone, Default)]
struct MonitorStore(Arc<TokioMutex<HashMap<String, WeakSshHandle>>>);

/// 运行中的端口转发任务：rule_id → JoinHandle。
#[derive(Clone)]
struct PfStore(Arc<TokioMutex<HashMap<i64, tauri::async_runtime::JoinHandle<()>>>>);

/// 等待前端拉起的一次性堡垒机连接请求（仅驻留内存，绝不落盘）。
struct PendingLaunch(Mutex<Option<bastion::LaunchRequest>>);

/// 等待前端选择上传文件的 ZMODEM 会话。
#[derive(Clone)]
struct ZmodemUploadStore(
    Arc<TokioMutex<HashMap<String, tokio::sync::oneshot::Sender<Option<(String, Vec<u8>)>>>>>,
);

/// 正在进行的 SFTP 传输取消标记。
#[derive(Clone)]
struct SftpCancelStore(Arc<TokioMutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>);

fn log_event(db: &ssh::SharedDb, level: &str, target: &str, msg: &str) {
    let safe_msg = bastion::redact_log_text(msg);
    if let Ok(conn) = db.lock() {
        db::add_log(&conn, level, target, &safe_msg);
    }
}

fn emit_conn_log(app: &AppHandle, conn_id: Option<&str>, stage: &str, level: &str, msg: &str) {
    if let Some(cid) = conn_id {
        let safe_msg = bastion::redact_log_text(msg);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let _ = app.emit(
            "ssh-connect-log",
            serde_json::json!({
                "conn_id": cid,
                "ts": ts,
                "stage": stage,
                "level": level,
                "message": safe_msg,
            }),
        );
    }
}

/// 凭据读写：存 SQLite secrets 表（启用主密码加密时自动使用 AES-256-GCM 加解密）。
fn db_set_secret(
    db: &DbState,
    vault_state: &vault::VaultState,
    host_id: i64,
    secret: &str,
) -> Result<(), String> {
    let conn = db.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    let stored = vault::maybe_encrypt(&conn, vault_state, secret)?;
    db::set_secret(&conn, host_id, &stored)
}

fn db_get_secret(db: &DbState, host_id: i64) -> Result<Option<String>, String> {
    let conn = db.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::get_secret(&conn, host_id)
}

fn db_delete_secret(db: &DbState, host_id: i64) {
    if let Ok(conn) = db.0.lock() {
        db::delete_secret(&conn, host_id);
    }
}

// ---------- Vault（主密码静态加密） ----------

#[tauri::command]
fn vault_status(
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    Ok(vault::status(&conn, &vault_state))
}

#[tauri::command]
async fn vault_enable(
    password: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    let mut conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    vault::enable(&mut conn, &vault_state, &password)?;
    Ok(vault::status(&conn, &vault_state))
}

#[tauri::command]
async fn vault_unlock(
    password: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    vault::unlock(&conn, &vault_state, &password)?;
    Ok(vault::status(&conn, &vault_state))
}

#[tauri::command]
fn vault_lock(
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    vault::lock(&vault_state);
    let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    Ok(vault::status(&conn, &vault_state))
}

#[tauri::command]
async fn vault_change_password(
    current_password: String,
    new_password: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    let mut conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    vault::change_password(&mut conn, &vault_state, &current_password, &new_password)?;
    Ok(vault::status(&conn, &vault_state))
}

#[tauri::command]
async fn vault_disable(
    current_password: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<vault::VaultStatus, String> {
    let mut conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    vault::disable(&mut conn, &vault_state, &current_password)?;
    Ok(vault::status(&conn, &vault_state))
}

/// 供 ssh_connect / ssh_connect_saved 共用的内部连接流程（支持跳板机链式连接）。
/// 连接成功后更新 last_connected_at（若提供 host_id）。
async fn connect_core(
    app: AppHandle,
    state: State<'_, SessionStore>,
    ready_state: State<'_, SessionReadyStore>,
    state_zmodem: State<'_, ZmodemUploadStore>,
    db: ssh::SharedDb,
    vault_state: &vault::VaultState,
    host: String,
    port: u16,
    username: String,
    auth: Auth,
    host_id: Option<i64>,
    jump_host_id: Option<i64>,
    forward_agent: bool,
    tmux_session: Option<String>,
    conn_id: Option<String>,
) -> Result<String, String> {
    let tmux_cmd = match ssh::sanitize_tmux_session_name(tmux_session.as_deref())? {
        Some(name) => Some(ssh::build_tmux_attach_command(&name)?),
        None => None,
    };
    let target_label = format!("{username}@{host}:{port}");
    log_event(&db, "info", &target_label, "正在建立 SSH 连接…");
    let progress: Option<ssh::ProgressCb> = conn_id.clone().map(|cid| {
        let app_c = app.clone();
        Arc::new(move |stage: &str, level: &str, msg: &str| {
            emit_conn_log(&app_c, Some(&cid), stage, level, msg);
        }) as ssh::ProgressCb
    });
    let mut visited = std::collections::HashSet::new();
    if let Some(hid) = host_id {
        visited.insert(hid);
    }
    let prompt_store = app.state::<AuthPromptStore>().inner().clone();
    let auth_prompt: Option<ssh::AuthPromptCb> = conn_id.clone().map(|cid| {
        let app_c = app.clone();
        Arc::new(move |name: String, instructions: String, prompts: Vec<ssh::AuthPromptItem>| {
            let app_cc = app_c.clone();
            let store = prompt_store.clone();
            let cid_c = cid.clone();
            Box::pin(async move {
                let req_id = format!("ap-{}", AUTH_PROMPT_SEQ.fetch_add(1, Ordering::SeqCst));
                let (tx, rx) = tokio::sync::oneshot::channel::<Option<Vec<String>>>();
                store.0.lock().await.insert(req_id.clone(), tx);
                let payload = ssh::AuthPromptRequest {
                    request_id: req_id.clone(),
                    conn_id: cid_c,
                    name,
                    instructions,
                    prompts,
                };
                if app_cc.emit("ssh-auth-prompt", payload).is_err() {
                    store.0.lock().await.remove(&req_id);
                    return None;
                }
                match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
                    Ok(Ok(ans)) => ans,
                    _ => {
                        store.0.lock().await.remove(&req_id);
                        None
                    }
                }
            })
                as std::pin::Pin<
                    Box<dyn std::future::Future<Output = Option<Vec<String>>> + Send>,
                >
        }) as ssh::AuthPromptCb
    });
    let (handle, keepers) = match extras::connect_handle_with_jump_all(
        db.clone(),
        vault_state,
        &host,
        port,
        &username,
        &auth,
        jump_host_id,
        progress.clone(),
        &mut visited,
        0,
        forward_agent,
        auth_prompt,
    )
    .await
    {
        Ok(pair) => pair,
        Err(e) => {
            log_event(&db, "error", &target_label, &e);
            emit_conn_log(&app, conn_id.as_deref(), "error", "error", &e);
            return Err(e);
        }
    };
    let session = match SshSession::open_pty_on_handle_with_agent(handle, progress, forward_agent).await {
        Ok(s) => s,
        Err(e) => {
            drop(keepers);
            log_event(&db, "error", &target_label, &e);
            emit_conn_log(&app, conn_id.as_deref(), "error", "error", &e);
            return Err(e);
        }
    };
    log_event(&db, "ok", &target_label, "SSH 连接成功");

    let SshSession { handle, channel } = session;
    let mut channel = channel.ok_or_else(|| "通道创建失败".to_string())?;

    // 连接成功 → 记录最近连接时间
    if let Some(hid) = host_id {
        if let Ok(conn) = db.lock() {
            let _ = db::touch_host(&conn, hid);
        }
    }

    let id = {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        format!("s{n}")
    };
    let id_for_return = id.clone();
    let handle = Arc::new(handle);
    let monitors = app.state::<MonitorStore>().inner().clone();
    if host_id.is_some() {
        monitors.0.lock().await.insert(id.clone(), Arc::downgrade(&handle));
    }

    let (tx, mut rx) = mpsc::channel::<ssh::SessionMsg>(128);
    let ready = Arc::new(tokio::sync::Notify::new());

    {
        let mut map = state.0.lock().await;
        map.insert(id.clone(), tx);
    }
    {
        let mut rmap = ready_state.0.lock().await;
        rmap.insert(id.clone(), ready.clone());
    }

    // 单任务持有 handle + channel：
    //   - 等待前端 `ssh_attach(id)` 就绪（最长 800ms 兜底；notify_one 保留 permit 防止提前唤醒丢信号）
    //   - channel.wait() 读取输出并以 base64 事件推给前端
    //   - 同时检测 lrzsz (sz / rz) ZMODEM 协议头并自动处理文件传输
    //   - rx 接收前端写入 / resize 指令
    //   - handle 在任务结束时 drop，连接随之关闭
    let z_store = state_zmodem.inner().clone();
    let ready_store_c = ready_state.inner().clone();
    let term_log_c = app.state::<term_log::TermLogStore>().inner().clone();
    tauri::async_runtime::spawn(async move {
        let sid = id.clone();
        let app = app.clone();
        let _ = tokio::time::timeout(std::time::Duration::from_millis(800), ready.notified()).await;
        ready_store_c.0.lock().await.remove(&sid);
        if let Some(cmd) = tmux_cmd {
            let _ = tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            let _ = channel.data_bytes(cmd.into_bytes()).await;
        }
        let mut detector = zmodem::Detector::default();
        loop {
            tokio::select! {
                msg = channel.wait() => {
                    match msg {
                        Some(ChannelMsg::Data { data }) => {
                            if let Some(mode) = detector.feed(&data) {
                                let res = match mode {
                                    zmodem::Detected::Download => {
                                        handle_zmodem_download(&app, &sid, &db, &target_label, &mut channel, &data).await
                                    }
                                    zmodem::Detected::Upload => {
                                        handle_zmodem_upload(&app, &sid, &db, &target_label, &z_store, &mut channel).await
                                    }
                                };
                                detector.reset();
                                if let Err(e) = res {
                                    let _ = app.emit("zmodem-error", serde_json::json!({ "sid": sid, "error": e }));
                                    log_event(&db, "error", &target_label, &format!("ZMODEM 失败: {e}"));
                                }
                                continue;
                            }
                            term_log_c.append_chunk(&sid, &target_label, &data);
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&data);
                            let _ = app.emit(format!("ssh-data-{sid}").as_str(), b64);
                        }
                        Some(ChannelMsg::ExitStatus { .. })
                        | Some(ChannelMsg::Eof)
                        | Some(ChannelMsg::Close)
                        | None => break,
                        Some(_) => {}
                    }
                }
                msg = rx.recv() => {
                    match msg {
                        Some(ssh::SessionMsg::Write(data)) => {
                            let _ = channel.data_bytes(data).await;
                        }
                        Some(ssh::SessionMsg::Resize { cols, rows }) => {
                            let _ = channel.window_change(cols, rows, 0, 0).await;
                        }
                        None => break, // 条目被移除（用户断开）
                    }
                }
            }
        }
        monitors.0.lock().await.remove(&sid);
        drop(handle);
        drop(keepers);
        log_event(&db, "info", &target_label, &format!("会话 {sid} 已关闭"));
        let _ = app.emit(format!("ssh-closed-{sid}").as_str(), ());
    });

    Ok(id_for_return)
}

/// 快速连接：参数直接来自表单。仅在连接并认证成功后才自动记住主机与凭据。
#[tauri::command]
async fn ssh_connect(
    host: String,
    port: u16,
    username: String,
    auth: Auth,
    jump_host_id: Option<i64>,
    forward_agent: Option<bool>,
    tmux_session: Option<String>,
    conn_id: Option<String>,
    app: AppHandle,
    session_state: State<'_, SessionStore>,
    ready_state: State<'_, SessionReadyStore>,
    zmodem_state: State<'_, ZmodemUploadStore>,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    let existing_id = {
        let conn = db_state
            .0
            .lock()
            .map_err(|_| "数据库被锁定".to_string())?;
        db::find_host(&conn, &host, port, &username, jump_host_id)
    }?;

    let forward_agent = forward_agent.unwrap_or(false);
    let clean_tmux = ssh::sanitize_tmux_session_name(tmux_session.as_deref())?;
    let session_id = connect_core(
        app,
        session_state,
        ready_state,
        zmodem_state,
        db_state.0.clone(),
        &vault_state,
        host.clone(),
        port,
        username.clone(),
        auth.clone(),
        existing_id,
        jump_host_id,
        forward_agent,
        clean_tmux.clone(),
        conn_id,
    )
    .await?;

    // 连接与认证成功后，再将新主机与凭据入簿（避免输错密码或地址也落盘）
    if existing_id.is_none() {
        let (auth_type, key_path, secret) = match &auth {
            Auth::Password { password } => (
                "password".to_string(),
                None,
                if password.is_empty() { None } else { Some(password.clone()) },
            ),
            Auth::Key { key_path, .. } => {
                ("key".to_string(), Some(key_path.clone()), None)
            }
            Auth::Agent => ("agent".to_string(), None, None),
            Auth::KeyboardInteractive => ("keyboard_interactive".to_string(), None, None),
        };
        let input = db::HostInput {
            id: None,
            label: format!("{username}@{host}"),
            group_name: "默认".to_string(),
            hostname: host,
            port,
            username,
            auth_type,
            key_path,
            jump_host_id,
            forward_agent,
            tmux_session: clean_tmux,
            secret,
        };
        if let Ok(conn) = db_state.0.lock() {
            if let Ok(id) = db::save_host(&conn, &input) {
                let _ = db::touch_host(&conn, id);
                if let Auth::Password { password } = &auth {
                    if !password.is_empty() {
                        if let Ok(stored) = vault::maybe_encrypt(&conn, &vault_state, password) {
                            let _ = db::set_secret(&conn, id, &stored);
                        }
                    }
                }
            }
        }
    }

    Ok(session_id)
}

/// 查询是否存在由堡垒机 CLI 拉起的待连接请求（返回脱敏 DTO，绝不回传密码）。
#[tauri::command]
fn bastion_pending_info(pending: State<'_, PendingLaunch>) -> Option<bastion::LaunchInfoDto> {
    pending
        .0
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(bastion::LaunchInfoDto::from))
}

/// 执行一次性堡垒机连接：凭据仅从内存读取，不落盘、不写入主机簿，认证结束后自动清理。
#[tauri::command]
async fn bastion_connect_pending(
    conn_id: Option<String>,
    app: AppHandle,
    pending: State<'_, PendingLaunch>,
    session_state: State<'_, SessionStore>,
    ready_state: State<'_, SessionReadyStore>,
    zmodem_state: State<'_, ZmodemUploadStore>,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    let req = pending
        .0
        .lock()
        .map_err(|_| "启动状态被锁定".to_string())?
        .take()
        .ok_or_else(|| "没有待处理的堡垒机连接请求".to_string())?;

    let target_label = req.target_label();
    let summary_msg = format!("堡垒机拉起: {}", req.redacted_summary());
    log_event(&db_state.0, "info", &target_label, &summary_msg);
    emit_conn_log(&app, conn_id.as_deref(), "tcp", "info", &summary_msg);
    for w in &req.warnings {
        log_event(&db_state.0, "warn", &target_label, w);
        emit_conn_log(&app, conn_id.as_deref(), "tcp", "warn", w);
    }
    if req.interactive_only {
        let mode_msg = "已启用仅交互模式 (--interactive-only)：仅建立单条 shell 通道，跳过 exec 探测与额外通道";
        log_event(&db_state.0, "info", &target_label, mode_msg);
        emit_conn_log(&app, conn_id.as_deref(), "tcp", "info", mode_msg);
    }

    let auth = if let Some(key_path) = req.key_path.clone() {
        Auth::Key {
            key_path,
            passphrase: req.password.as_ref().map(|s| s.expose().to_string()),
        }
    } else {
        Auth::Password {
            password: req
                .password
                .as_ref()
                .map(|s| s.expose().to_string())
                .unwrap_or_default(),
        }
    };

    // host_id 传 None，避免将堡垒机一次性票据/临时会话写入 hosts 表或 secrets 表
    let host = req.host.clone();
    let port = req.port;
    let username = req.username.clone();
    // 立即 drop req，触发 SensitiveString 内存清零
    drop(req);

    connect_core(
        app,
        session_state,
        ready_state,
        zmodem_state,
        db_state.0.clone(),
        &vault_state,
        host,
        port,
        username,
        auth,
        None,
        None,
        false,
        None,
        conn_id,
    )
    .await
}

/// 从主机簿连接：按 id 读取主机记录和凭据（支持跳板机链式连接）。
#[tauri::command]
async fn ssh_connect_saved(
    host_id: i64,
    conn_id: Option<String>,
    app: AppHandle,
    session_state: State<'_, SessionStore>,
    ready_state: State<'_, SessionReadyStore>,
    zmodem_state: State<'_, ZmodemUploadStore>,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    let (record, auth) = load_saved_auth(&db_state.0, &vault_state, host_id)?;

    connect_core(
        app,
        session_state,
        ready_state,
        zmodem_state,
        db_state.0.clone(),
        &vault_state,
        record.hostname,
        record.port,
        record.username,
        auth,
        Some(host_id),
        record.jump_host_id,
        record.forward_agent,
        record.tmux_session,
        conn_id,
    )
    .await
}

/// 前端完成 `ssh-data-{id}` / `ssh-closed-{id}` 监听器挂载后通知后端开始推流。
#[tauri::command]
async fn ssh_attach(id: String, ready_state: State<'_, SessionReadyStore>) -> Result<(), String> {
    if let Some(notify) = ready_state.0.lock().await.remove(&id) {
        notify.notify_one();
    }
    Ok(())
}

#[tauri::command]
async fn ssh_write(id: String, data: String, state: State<'_, SessionStore>) -> Result<(), String> {
    // 参数名必须与前端 invoke('ssh_write', { id, data }) 一致，否则静默失败
    let data = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|e| format!("base64 解码失败: {e}"))?;
    let tx = state
        .0
        .lock()
        .await
        .get(&id)
        .ok_or_else(|| format!("会话 {id} 不存在"))?
        .clone();
    tx.send(ssh::SessionMsg::Write(data))
        .await
        .map_err(|_| "会话已关闭".to_string())
}

#[tauri::command]
async fn ssh_resize(
    id: String,
    cols: u32,
    rows: u32,
    state: State<'_, SessionStore>,
) -> Result<(), String> {
    let tx = state
        .0
        .lock()
        .await
        .get(&id)
        .ok_or_else(|| format!("会话 {id} 不存在"))?
        .clone();
    tx.send(ssh::SessionMsg::Resize { cols, rows })
        .await
        .map_err(|_| "会话已关闭".to_string())
}

#[tauri::command]
async fn ssh_disconnect(
    id: String,
    app: AppHandle,
    state: State<'_, SessionStore>,
    ready_state: State<'_, SessionReadyStore>,
    zmodem_state: State<'_, ZmodemUploadStore>,
) -> Result<(), String> {
    state.0.lock().await.remove(&id);
    ready_state.0.lock().await.remove(&id);
    if let Some(tx) = zmodem_state.0.lock().await.remove(&id) {
        let _ = tx.send(None);
    }
    // 事件由读写任务在退出前发出；这里兜底通知一次
    let _ = app.emit(format!("ssh-closed-{id}").as_str(), ());
    Ok(())
}

/// 返回当前应用版本与 GitHub 仓库信息。
#[tauri::command]
fn app_version_info() -> updater::VersionInfo {
    updater::version_info()
}

/// 检查 GitHub Releases（`Eilens/termix`）是否存在新版本。
#[tauri::command]
async fn check_for_updates() -> Result<updater::UpdateCheckResult, String> {
    tokio::task::spawn_blocking(updater::check_github_update)
        .await
        .map_err(|e| format!("检查更新任务异常: {e}"))
}

/// 在系统默认浏览器中打开外部链接（严格校验 http/https，拒绝控制字符与空白）。
#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"') {
        return Err("链接包含非法字符".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .spawn()
            .map_err(|e| format!("打开浏览器失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["--", trimmed])
            .spawn()
            .map_err(|e| format!("打开浏览器失败: {e}"))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .args(["--", trimmed])
            .spawn()
            .map_err(|e| format!("打开浏览器失败: {e}"))?;
    }
    Ok(())
}

// ---------- 真正 SFTP 子系统（russh-sftp 4.0） ----------

#[tauri::command]
async fn sftp_list(
    host_id: i64,
    path: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<serde_json::Value, String> {
    let (resolved, entries) = extras::sftp_list_dir(&db_state.0, &vault_state, host_id, &path).await?;
    Ok(serde_json::json!({ "path": resolved, "entries": entries }))
}

#[tauri::command]
async fn sftp_read_preview(
    host_id: i64,
    path: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    extras::sftp_read_preview(&db_state.0, &vault_state, host_id, &path).await
}

#[tauri::command]
async fn sftp_read_text(
    host_id: i64,
    path: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<extras::SftpTextFile, String> {
    extras::sftp_read_text(&db_state.0, &vault_state, host_id, &path).await
}

#[tauri::command]
async fn sftp_save_text(
    host_id: i64,
    remote_path: String,
    content: String,
    overwrite: bool,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    extras::sftp_save_text(&db_state.0, &vault_state, host_id, &remote_path, &content, overwrite).await
}

#[tauri::command]
async fn sftp_mkdir(
    host_id: i64,
    path: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<(), String> {
    extras::sftp_mkdir(&db_state.0, &vault_state, host_id, &path).await
}

#[tauri::command]
async fn sftp_rename(
    host_id: i64,
    old_path: String,
    new_path: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<(), String> {
    extras::sftp_rename(&db_state.0, &vault_state, host_id, &old_path, &new_path).await
}

#[tauri::command]
async fn sftp_remove(
    host_id: i64,
    path: String,
    is_dir: bool,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<(), String> {
    extras::sftp_remove(&db_state.0, &vault_state, host_id, &path, is_dir).await
}

#[tauri::command]
async fn sftp_chmod(
    host_id: i64,
    path: String,
    mode: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    extras::sftp_chmod(&db_state.0, &vault_state, host_id, &path, &mode).await
}

#[tauri::command]
async fn sftp_cancel_transfer(
    transfer_id: String,
    cancel_store: State<'_, SftpCancelStore>,
) -> Result<(), String> {
    if let Some(flag) = cancel_store.0.lock().await.get(&transfer_id) {
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
async fn sftp_download(
    host_id: i64,
    remote_path: String,
    filename: String,
    transfer_id: Option<String>,
    app: AppHandle,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
    cancel_store: State<'_, SftpCancelStore>,
) -> Result<serde_json::Value, String> {
    let default_dir = zmodem::downloads_dir();
    let dl_dir = tokio::task::spawn_blocking(move || pick_folder_dialog(&default_dir))
        .await
        .map_err(|e| format!("打开目录选择框失败: {e}"))?
        .ok_or_else(|| "已取消下载".to_string())?;
    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Some(ref tid) = transfer_id {
        cancel_store.0.lock().await.insert(tid.clone(), cancel_flag.clone());
    }
    let progress_cb: Option<extras::SftpProgressCb> = transfer_id.as_ref().map(|tid| {
        let app_c = app.clone();
        let tid_c = tid.clone();
        let name_c = filename.clone();
        Arc::new(move |done: u64, total: u64| {
            let _ = app_c.emit("sftp-progress", serde_json::json!({
                "id": tid_c, "dir": "down", "name": name_c, "done": done, "total": total, "state": "running"
            }));
        }) as extras::SftpProgressCb
    });
    let res = extras::sftp_download_file_with_progress(
        &db_state.0,
        &vault_state,
        host_id,
        &remote_path,
        &dl_dir,
        &filename,
        Some(cancel_flag),
        progress_cb,
    )
    .await;
    if let Some(ref tid) = transfer_id {
        cancel_store.0.lock().await.remove(tid);
        let state = match &res {
            Ok(_) => "done",
            Err(e) if e.contains("取消") => "cancelled",
            Err(_) => "error",
        };
        let _ = app.emit("sftp-progress", serde_json::json!({ "id": tid, "state": state }));
    }
    let (saved, bytes) = res?;
    Ok(serde_json::json!({ "path": saved, "bytes": bytes }))
}

#[tauri::command]
async fn sftp_upload(
    host_id: i64,
    remote_dir: String,
    filename: String,
    data_b64: String,
    overwrite: bool,
    transfer_id: Option<String>,
    app: AppHandle,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
    cancel_store: State<'_, SftpCancelStore>,
) -> Result<String, String> {
    if data_b64.len() > (64usize * 1024 * 1024).div_ceil(3) * 4 {
        return Err("单文件上传暂限制 64 MiB 以内".into());
    }
    let data = base64::engine::general_purpose::STANDARD
        .decode(data_b64.as_bytes())
        .map_err(|e| format!("base64 解码失败: {e}"))?;
    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Some(ref tid) = transfer_id {
        cancel_store.0.lock().await.insert(tid.clone(), cancel_flag.clone());
    }
    let progress_cb: Option<extras::SftpProgressCb> = transfer_id.as_ref().map(|tid| {
        let app_c = app.clone();
        let tid_c = tid.clone();
        let name_c = filename.clone();
        Arc::new(move |done: u64, total: u64| {
            let _ = app_c.emit("sftp-progress", serde_json::json!({
                "id": tid_c, "dir": "up", "name": name_c, "done": done, "total": total, "state": "running"
            }));
        }) as extras::SftpProgressCb
    });
    let res = extras::sftp_upload_file_with_progress(
        &db_state.0,
        &vault_state,
        host_id,
        &remote_dir,
        &filename,
        &data,
        overwrite,
        Some(cancel_flag),
        progress_cb,
    )
    .await;
    if let Some(ref tid) = transfer_id {
        cancel_store.0.lock().await.remove(tid);
        let state = match &res {
            Ok(_) => "done",
            Err(e) if e.contains("取消") => "cancelled",
            Err(_) => "error",
        };
        let _ = app.emit("sftp-progress", serde_json::json!({ "id": tid, "state": state }));
    }
    res
}

// ---------- 实时服务器监控采样 ----------

#[tauri::command]
async fn monitor_sample(
    session_id: String,
    mon_store: State<'_, MonitorStore>,
) -> Result<Option<extras::MonitorSample>, String> {
    let handle = mon_store.0.lock().await.get(&session_id)
        .and_then(std::sync::Weak::upgrade)
        .ok_or_else(|| "监控会话已关闭".to_string())?;
    tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let mut channel = handle.channel_open_session().await.map_err(|e| e.to_string())?;
        drop(handle);
        channel.exec(true, extras::MONITOR_PROBE_CMD).await.map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if out.len() + data.len() > 65536 { return Err("采样输出过长".to_string()); }
                    out.extend_from_slice(&data);
                }
                ChannelMsg::Failure => return Err("服务器拒绝监控采样".to_string()),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(extras::parse_monitor_output(&String::from_utf8_lossy(&out)))
    }).await.map_err(|_| "监控采样超时".to_string())?
}

#[tauri::command]
async fn ops_inspect(
    session_id: String,
    kind: String,
    mon_store: State<'_, MonitorStore>,
) -> Result<String, String> {
    let cmd = match kind.as_str() {
        "procs" => "ps -eo pid,pcpu,pmem,comm --sort=-pcpu 2>/dev/null | head -n 36",
        "ports" => "(ss -tlnp 2>/dev/null || netstat -tlnp 2>/dev/null) | head -n 48",
        "docker" => "if command -v docker >/dev/null 2>&1; then docker ps -a --format '{{.ID}}\\t{{.Names}}\\t{{.Status}}\\t{{.Image}}' 2>&1 | head -n 60; else echo '__NO_DOCKER__'; fi",
        "services" => "if command -v systemctl >/dev/null 2>&1; then systemctl list-units --type=service --state=running,failed --no-pager --no-legend 2>/dev/null | head -n 60; else echo '__NO_SYSTEMD__'; fi",
        _ => return Err("不支持的巡检类型".to_string()),
    };
    let handle = mon_store.0.lock().await.get(&session_id)
        .and_then(std::sync::Weak::upgrade)
        .ok_or_else(|| "会话已关闭或不支持运维巡检".to_string())?;
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let mut channel = handle.channel_open_session().await.map_err(|e| e.to_string())?;
        drop(handle);
        channel.exec(true, cmd).await.map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    let take = data.len().min(128usize * 1024 - out.len());
                    out.extend_from_slice(&data[..take]);
                    if out.len() >= 128usize * 1024 {
                        break;
                    }
                }
                ChannelMsg::Failure => return Err("服务器拒绝执行巡检命令".to_string()),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(String::from_utf8_lossy(&out).to_string())
    }).await.map_err(|_| "巡检命令执行超时".to_string())?
}

// ---------- 主机簿 / Snippets JSON 导入导出备份 ----------

#[tauri::command]
fn backup_export(
    include_secrets: bool,
    passphrase: Option<String>,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    let pw = passphrase
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (json, ext) = {
        let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
        if let Some(p) = pw {
            (
                extras::build_encrypted_backup_json(&conn, &vault_state, include_secrets, p)?,
                "enc.json",
            )
        } else {
            (
                extras::build_backup_json(&conn, &vault_state, include_secrets)?,
                "json",
            )
        }
    };
    let dir = zmodem::downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建导出目录失败: {e}"))?;
    let filename = format!("termix-backup-{}.{ext}", db::now_ts());
    let path = zmodem::unique_download_path(&dir, &filename);
    std::fs::write(&path, json.as_bytes()).map_err(|e| format!("写入备份文件失败: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
fn backup_import(
    json_text: String,
    passphrase: Option<String>,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<extras::BackupImportSummary, String> {
    let mut conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    extras::import_backup_json_with_password(&mut conn, &vault_state, &json_text, passphrase.as_deref())
}

/// 解析 OpenSSH `~/.ssh/config` 条目（用于一键导入主机簿）。
#[derive(Debug, Clone, serde::Serialize)]
struct SshConfigEntry {
    label: String,
    hostname: String,
    port: u16,
    username: String,
    key_path: Option<String>,
}

fn parse_ssh_config(content: &str) -> Vec<SshConfigEntry> {
    let mut entries = Vec::new();
    let mut cur_aliases: Vec<String> = Vec::new();
    let mut hostname: Option<String> = None;
    let mut port: u16 = 22;
    let mut username: Option<String> = None;
    let mut key_path: Option<String> = None;

    let flush = |aliases: &mut Vec<String>,
                 hn: &mut Option<String>,
                 p: &mut u16,
                 u: &mut Option<String>,
                 kp: &mut Option<String>,
                 out: &mut Vec<SshConfigEntry>| {
        for alias in aliases.drain(..) {
            if alias.is_empty() || alias.contains('*') || alias.contains('?') || alias.starts_with('!') {
                continue;
            }
            let target_host = hn.clone().unwrap_or_else(|| alias.clone());
            out.push(SshConfigEntry {
                label: alias,
                hostname: target_host,
                port: *p,
                username: u.clone().unwrap_or_else(|| "root".to_string()),
                key_path: kp.clone(),
            });
        }
        *hn = None;
        *p = 22;
        *u = None;
        *kp = None;
    };

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c.is_ascii_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts.next().unwrap_or("").trim().trim_matches('"').to_string();
        if key.is_empty() || val.is_empty() {
            continue;
        }
        match key.as_str() {
            "host" => {
                flush(&mut cur_aliases, &mut hostname, &mut port, &mut username, &mut key_path, &mut entries);
                cur_aliases = val.split_whitespace().map(|s| s.to_string()).collect();
            }
            "match" => {
                flush(&mut cur_aliases, &mut hostname, &mut port, &mut username, &mut key_path, &mut entries);
            }
            "hostname" => hostname = Some(val),
            "port" => {
                if let Ok(parsed) = val.parse::<u16>() {
                    if parsed > 0 {
                        port = parsed;
                    }
                }
            }
            "user" => username = Some(val),
            "identityfile" => {
                if key_path.is_none() {
                    key_path = Some(val);
                }
            }
            _ => {}
        }
    }
    flush(&mut cur_aliases, &mut hostname, &mut port, &mut username, &mut key_path, &mut entries);
    entries
}

/// 读取本机 `~/.ssh/config` 并解析出可导入的主机列表。
#[tauri::command]
fn ssh_config_preview() -> Result<Vec<SshConfigEntry>, String> {
    let path = ssh::expand_tilde("~/.ssh/config");
    if !path.is_file() {
        return Err(format!("未找到 SSH 配置文件：{}", path.display()));
    }
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    Ok(parse_ssh_config(&content))
}

/// 将终端输出缓冲导出到用户下载目录（自动清洗文件名并避免覆盖）。
#[tauri::command]
fn save_terminal_log(filename: String, content: String) -> Result<String, String> {
    let dir = zmodem::downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建下载目录失败: {e}"))?;
    let path = zmodem::unique_download_path(&dir, &filename);
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("保存日志失败: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

static AUTH_PROMPT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Default)]
struct AuthPromptStore(
    Arc<TokioMutex<HashMap<String, tokio::sync::oneshot::Sender<Option<Vec<String>>>>>>,
);

#[tauri::command]
async fn ssh_auth_prompt_respond(
    request_id: String,
    responses: Option<Vec<String>>,
    prompt_state: State<'_, AuthPromptStore>,
) -> Result<(), String> {
    if let Some(tx) = prompt_state.0.lock().await.remove(&request_id) {
        let _ = tx.send(responses);
    }
    Ok(())
}

#[tauri::command]
async fn ssh_agent_status() -> Result<ssh::AgentStatus, String> {
    Ok(ssh::probe_ssh_agent().await)
}

/// 查询当前运行平台信息，供前端自适应默认 Shell、快捷键与占位符。
#[tauri::command]
fn platform_info() -> serde_json::Value {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let default_shell = if cfg!(target_os = "windows") {
        "powershell"
    } else if cfg!(target_os = "macos") {
        "zsh"
    } else {
        "bash"
    };
    serde_json::json!({
        "os": os,
        "arch": arch,
        "default_shell": default_shell,
    })
}

/// 打开一个本地终端会话（Windows: powershell/cmd/pwsh/wsl；macOS/Linux: zsh/bash/sh/pwsh）。
#[tauri::command]
async fn local_cmd_open(
    shell: Option<String>,
    app: AppHandle,
    state: State<'_, SessionStore>,
) -> Result<String, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    let default_mode = if cfg!(target_os = "windows") {
        "powershell"
    } else if cfg!(target_os = "macos") {
        "zsh"
    } else {
        "bash"
    };
    let raw_mode = shell.unwrap_or_else(|| default_mode.to_string());
    let mode = if cfg!(target_os = "windows") {
        raw_mode
    } else {
        match raw_mode.as_str() {
            "zsh" | "bash" | "sh" | "pwsh" => raw_mode,
            // 若数据库从 Windows 同步/复制了 powershell/cmd/wsl，在 macOS/Linux 上优雅回退到系统默认 Shell
            _ => default_mode.to_string(),
        }
    };

    #[cfg(target_os = "windows")]
    let mut cmd = match mode.as_str() {
        "cmd" => {
            let mut c = Command::new("cmd.exe");
            c.args(["/Q", "/K", "chcp 65001 >nul"]);
            c
        }
        "pwsh" => {
            let mut c = Command::new("pwsh.exe");
            c.args(["-NoExit", "-ExecutionPolicy", "Bypass"]);
            c
        }
        "wsl" => Command::new("wsl.exe"),
        _ => {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoExit", "-ExecutionPolicy", "Bypass"]);
            c
        }
    };

    #[cfg(not(target_os = "windows"))]
    let mut cmd = match mode.as_str() {
        "bash" => {
            let mut c = Command::new("/bin/bash");
            c.arg("-i");
            c
        }
        "sh" => {
            let mut c = Command::new("/bin/sh");
            c.arg("-i");
            c
        }
        "pwsh" => {
            let mut c = Command::new("pwsh");
            c.arg("-NoExit");
            c
        }
        "zsh" => {
            let mut c = Command::new("/bin/zsh");
            c.arg("-i");
            c
        }
        _ => {
            let user_shell = std::env::var("SHELL").unwrap_or_else(|_| {
                if cfg!(target_os = "macos") {
                    "/bin/zsh".to_string()
                } else {
                    "/bin/bash".to_string()
                }
            });
            let mut c = Command::new(user_shell);
            c.arg("-i");
            c
        }
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        cmd.current_dir(home);
    }
    #[cfg(not(target_os = "windows"))]
    {
        cmd.env("TERM", "xterm-256color");
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && mode == "pwsh" => {
            return Err("未检测到 PowerShell 7 (pwsh)，请先安装或在「设置 → 本地默认终端」中切换其他 Shell".to_string());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && mode == "wsl" => {
            return Err("未检测到 WSL (wsl.exe)，请先启用或在「设置 → 本地默认终端」中切换为 Windows PowerShell 5.1 或 CMD".to_string());
        }
        Err(e) => return Err(format!("启动 {mode} 失败: {e}")),
    };
    let mut stdin = child.stdin.take().ok_or_else(|| "无法打开终端 stdin".to_string())?;
    let stdout = child.stdout.take().ok_or_else(|| "无法打开终端 stdout".to_string())?;
    let stderr = child.stderr.take().ok_or_else(|| "无法打开终端 stderr".to_string())?;

    #[cfg(target_os = "windows")]
    if mode == "powershell" || mode == "pwsh" {
        let _ = stdin.write_all(b"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; [Console]::InputEncoding = [System.Text.Encoding]::UTF8\r\n");
        let _ = stdin.flush();
    }

    let line_ending: &[u8] = if cfg!(target_os = "windows") { b"\r\n" } else { b"\n" };

    let id = {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        format!("local-{n}")
    };
    let (tx, mut rx) = mpsc::channel::<ssh::SessionMsg>(128);
    state.0.lock().await.insert(id.clone(), tx);

    let child_arc = Arc::new(Mutex::new(Some(child)));

    // stdout / stderr -> 前端 xterm.js
    for mut stream in [Box::new(stdout) as Box<dyn Read + Send>, Box::new(stderr) as Box<dyn Read + Send>] {
        let app_c = app.clone();
        let sid = id.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let s = String::from_utf8_lossy(&buf[..n]).replace("\r\n", "\n").replace('\n', "\r\n");
                        let b64 = base64::engine::general_purpose::STANDARD.encode(s.as_bytes());
                        let _ = app_c.emit(format!("ssh-data-{sid}").as_str(), b64);
                    }
                }
            }
        });
    }

    // 前端输入 -> shell stdin（带本地回显，避免管道模式看不到输入）
    let sid_w = id.clone();
    let app_w = app.clone();
    let child_w = child_arc.clone();
    tauri::async_runtime::spawn(async move {
        let mut line_buf = Vec::<u8>::new();
        while let Some(msg) = rx.recv().await {
            match msg {
                ssh::SessionMsg::Write(data) => {
                    for b in data {
                        match b {
                            b'\r' | b'\n' => {
                                let _ = app_w.emit(
                                    format!("ssh-data-{sid_w}").as_str(),
                                    base64::engine::general_purpose::STANDARD.encode(b"\r\n"),
                                );
                                line_buf.extend_from_slice(line_ending);
                                if stdin.write_all(&line_buf).is_err() || stdin.flush().is_err() {
                                    break;
                                }
                                line_buf.clear();
                            }
                            0x08 | 0x7f => {
                                if !line_buf.is_empty() {
                                    // 删除最后一个 UTF-8 字符
                                    while let Some(last) = line_buf.pop() {
                                        if last & 0xC0 != 0x80 {
                                            break;
                                        }
                                    }
                                    let _ = app_w.emit(
                                        format!("ssh-data-{sid_w}").as_str(),
                                        base64::engine::general_purpose::STANDARD.encode(b"\x08 \x08"),
                                    );
                                }
                            }
                            0x17 => {
                                // Ctrl+W: 删除光标前一个单词（UNIX word-rubout）
                                let mut removed = 0usize;
                                while let Some(&last) = line_buf.last() {
                                    if last != b' ' && last != b'\t' {
                                        break;
                                    }
                                    line_buf.pop();
                                    removed += 1;
                                }
                                while let Some(last) = line_buf.pop() {
                                    if last == b' ' || last == b'\t' {
                                        line_buf.push(last);
                                        break;
                                    }
                                    if last & 0xC0 != 0x80 {
                                        removed += 1;
                                    }
                                }
                                if removed > 0 {
                                    let erase = "\x08 \x08".repeat(removed);
                                    let _ = app_w.emit(
                                        format!("ssh-data-{sid_w}").as_str(),
                                        base64::engine::general_purpose::STANDARD.encode(erase.as_bytes()),
                                    );
                                }
                            }
                            0x03 => {
                                // Ctrl+C: 清空当前输入行
                                line_buf.clear();
                                let _ = app_w.emit(
                                    format!("ssh-data-{sid_w}").as_str(),
                                    base64::engine::general_purpose::STANDARD.encode(b"^C\r\n"),
                                );
                                let _ = stdin.write_all(line_ending);
                                let _ = stdin.flush();
                            }
                            _ => {
                                line_buf.push(b);
                                let _ = app_w.emit(
                                    format!("ssh-data-{sid_w}").as_str(),
                                    base64::engine::general_purpose::STANDARD.encode([b]),
                                );
                            }
                        }
                    }
                }
                ssh::SessionMsg::Resize { .. } => {}
            }
        }
        if let Ok(mut guard) = child_w.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        let _ = app_w.emit(format!("ssh-closed-{sid_w}").as_str(), ());
    });

    Ok(id)
}

// ---------- ZMODEM (lrzsz) ----------

/// 打开系统原生文件夹选择对话框（零额外依赖）。取消时返回 None。
fn pick_folder_dialog(default_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        // 通过环境变量传入初始路径，避免将路径拼入 PowerShell 脚本产生注入风险
        let script = "Add-Type -AssemblyName System.Windows.Forms; \
             $f = New-Object System.Windows.Forms.Form; $f.TopMost = $true; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = '选择 sz 文件保存目录'; \
             if ($env:TERMIX_DL_INIT) { $d.SelectedPath = $env:TERMIX_DL_INIT }; \
             $d.ShowNewFolderButton = $true; \
             if ($d.ShowDialog($f) -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.SelectedPath } \
             $f.Dispose()";
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", script])
            .env("TERMIX_DL_INIT", default_dir.as_os_str())
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if s.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(s);
        if p.is_dir() {
            return Some(p);
        }
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        // 通过 argv 传参，避免路径中的引号/换行/控制字符引发 AppleScript 注入
        let script = "on run argv\n\
             set initPath to item 1 of argv\n\
             return POSIX path of (choose folder with prompt \"选择 sz 文件保存目录\" default location POSIX file initPath)\n\
             end run";
        let output = std::process::Command::new("osascript")
            .args(["-e", script, "--"])
            .arg(default_dir.as_os_str())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if s.is_empty() {
            return None;
        }
        let p = std::path::PathBuf::from(s);
        return if p.is_dir() { Some(p) } else { None };
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let init = default_dir.to_string_lossy().to_string();
        // 优先调用 Linux 桌面原生目录选择框（zenity / kdialog），无 GUI 工具时回退默认下载目录
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=选择 sz 文件保存目录",
                &format!("--filename={init}/"),
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let p = std::path::PathBuf::from(s);
                if p.is_dir() {
                    return Some(p);
                }
            } else {
                // 用户取消（exit 1）
                return None;
            }
        } else if let Ok(out) = std::process::Command::new("kdialog")
            .args(["--getexistingdirectory", &init, "--title", "选择 sz 文件保存目录"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let p = std::path::PathBuf::from(s);
                if p.is_dir() {
                    return Some(p);
                }
            } else {
                return None;
            }
        }
        Some(default_dir.to_path_buf())
    }
}

/// 处理 `sz`（弹窗让用户选择保存目录，接收文件并保存）。
async fn handle_zmodem_download(
    app: &AppHandle,
    sid: &str,
    db: &ssh::SharedDb,
    target_label: &str,
    channel: &mut russh::Channel<russh::client::Msg>,
    _initial: &[u8],
) -> Result<(), String> {
    let default_dir = zmodem::downloads_dir();
    let _ = app.emit("zmodem-status", serde_json::json!({ "sid": sid, "msg": "请选择 sz 保存目录…" }));
    let dl_dir = match tokio::task::spawn_blocking(move || pick_folder_dialog(&default_dir))
        .await
        .map_err(|e| format!("打开目录选择框失败: {e}"))?
    {
        Some(dir) => dir,
        None => {
            let _ = channel.data_bytes(zmodem::abort_seq()).await;
            let _ = app.emit("zmodem-status", serde_json::json!({ "sid": sid, "msg": "已取消 sz 下载" }));
            return Ok(());
        }
    };

    let _ = app.emit("zmodem-status", serde_json::json!({ "sid": sid, "msg": "检测到 sz 下载，正在准备接收…" }));
    let mut reader = zmodem::ByteReader::new();
    let zrinit_flags = [0, 0, 0, zmodem::CANOVIO | zmodem::CANFC32];
    let zrinit = zmodem::encode_hex_header(zmodem::ZRINIT, zrinit_flags);
    channel.data_bytes(zrinit.clone()).await.map_err(|e| format!("发送 ZRINIT 失败: {e}"))?;

    const MAX_DOWNLOAD_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB
    struct PartialFileGuard {
        path: Option<std::path::PathBuf>,
        file: Option<std::fs::File>,
    }
    impl PartialFileGuard {
        fn new(path: std::path::PathBuf, file: std::fs::File) -> Self {
            Self { path: Some(path), file: Some(file) }
        }
        fn commit(mut self) -> std::path::PathBuf {
            self.file.take();
            self.path.take().unwrap()
        }
    }
    impl Drop for PartialFileGuard {
        fn drop(&mut self) {
            self.file.take();
            if let Some(p) = self.path.take() {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    let mut current_file: Option<(PartialFileGuard, String, u64, u64, std::time::Instant, std::time::Instant)> = None;

    loop {
        let hdr = zmodem::read_header(&mut reader, channel).await?;
        match hdr.frame_type {
            zmodem::ZSINIT => {
                let _ = zmodem::read_subpacket(&mut reader, channel, hdr.is_crc32).await?;
                let ack = zmodem::encode_hex_header(zmodem::ZACK, [0, 0, 0, 0]);
                let _ = channel.data_bytes(ack).await;
            }
            zmodem::ZFILE => {
                let (info, _) = zmodem::read_subpacket(&mut reader, channel, hdr.is_crc32).await?;
                let (raw_name, total_size) = zmodem::parse_zfile_info(&info);
                if total_size > MAX_DOWNLOAD_FILE_BYTES {
                    let _ = channel.data_bytes(zmodem::abort_seq()).await;
                    return Err("文件大小超过 4 GiB 安全上限，已中止下载".to_string());
                }
                let path = zmodem::unique_download_path(&dl_dir, &raw_name);
                let file = std::fs::File::create(&path)
                    .map_err(|e| format!("创建下载文件失败: {e}"))?;
                let _ = app.emit(
                    "zmodem-progress",
                    serde_json::json!({
                        "sid": sid, "mode": "download", "name": raw_name,
                        "done": 0, "total": total_size, "pct": 0, "speed": 0
                    }),
                );
                current_file = Some((PartialFileGuard::new(path, file), raw_name, 0, total_size, std::time::Instant::now(), std::time::Instant::now()));
                let zrpos = zmodem::encode_hex_header(zmodem::ZRPOS, zmodem::u32_to_flags(0));
                channel.data_bytes(zrpos).await.map_err(|e| format!("发送 ZRPOS 失败: {e}"))?;
            }
            zmodem::ZDATA => {
                let mut offset = zmodem::flags_to_u32(hdr.flags) as u64;
                loop {
                    let (chunk, frameend) = zmodem::read_subpacket(&mut reader, channel, hdr.is_crc32).await?;
                    if let Some((ref mut guard, ref name, ref mut written, total_size, started, ref mut last_emit)) = current_file {
                        let next_off = offset.saturating_add(chunk.len() as u64);
                        if next_off > MAX_DOWNLOAD_FILE_BYTES {
                            let _ = channel.data_bytes(zmodem::abort_seq()).await;
                            return Err("接收数据超过 4 GiB 安全上限，已中止下载并清理临时文件".to_string());
                        }
                        use std::io::Write;
                        if let Some(ref mut f) = guard.file {
                            f.write_all(&chunk).map_err(|e| format!("写入文件失败: {e}"))?;
                        }
                        offset = next_off;
                        *written = offset;
                        if last_emit.elapsed().as_millis() >= 100 {
                            let elapsed = started.elapsed().as_secs_f64().max(0.001);
                            let speed = (offset as f64 / elapsed) as u64;
                            let pct = if total_size > 0 { ((offset as f64 / total_size as f64) * 100.0).min(100.0) as u32 } else { 0 };
                            let _ = app.emit(
                                "zmodem-progress",
                                serde_json::json!({
                                    "sid": sid, "mode": "download", "name": name,
                                    "done": offset, "total": total_size, "pct": pct, "speed": speed
                                }),
                            );
                            *last_emit = std::time::Instant::now();
                        }
                    }
                    match frameend {
                        zmodem::ZCRCE => break,
                        zmodem::ZCRCG => continue,
                        zmodem::ZCRCQ | zmodem::ZCRCW => {
                            let ack = zmodem::encode_hex_header(
                                zmodem::ZACK,
                                zmodem::u32_to_flags(offset as u32),
                            );
                            let _ = channel.data_bytes(ack).await;
                            if frameend == zmodem::ZCRCW {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
            }
            zmodem::ZEOF => {
                if let Some((guard, name, size, _total, started, _)) = current_file.take() {
                    let path = guard.commit();
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let speed = (size as f64 / elapsed) as u64;
                    let _ = app.emit(
                        "zmodem-progress",
                        serde_json::json!({
                            "sid": sid, "mode": "download", "name": name,
                            "done": size, "total": size, "pct": 100, "speed": speed, "finished": true
                        }),
                    );
                    let path_str = path.to_string_lossy().to_string();
                    log_event(db, "ok", target_label, &format!("sz 下载完成: {path_str} ({size} bytes)"));
                    let _ = app.emit(
                        "zmodem-saved",
                        serde_json::json!({ "sid": sid, "name": name, "path": path_str, "size": size }),
                    );
                }
                channel.data_bytes(zrinit.clone()).await.map_err(|e| format!("发送 ZRINIT 失败: {e}"))?;
            }
            zmodem::ZFIN => {
                let zfin = zmodem::encode_hex_header(zmodem::ZFIN, [0, 0, 0, 0]);
                let _ = channel.data_bytes(zfin).await;
                let _ = app.emit("zmodem-status", serde_json::json!({ "sid": sid, "msg": "sz 传输结束" }));
                return Ok(());
            }
            zmodem::ZABORT | zmodem::ZCAN => {
                return Err("对方已取消 sz 传输".to_string());
            }
            _ => continue,
        }
    }
}

/// 处理 `rz`（通知前端弹出文件选择器，并将选中的文件发送给服务器）。
async fn handle_zmodem_upload(
    app: &AppHandle,
    sid: &str,
    db: &ssh::SharedDb,
    target_label: &str,
    z_store: &ZmodemUploadStore,
    channel: &mut russh::Channel<russh::client::Msg>,
) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<(String, Vec<u8>)>>();
    z_store.0.lock().await.insert(sid.to_string(), tx);
    let _ = app.emit("zmodem-request-upload", serde_json::json!({ "sid": sid }));

    let picked_res = tokio::time::timeout(std::time::Duration::from_secs(120), rx)
        .await
        .map_err(|_| "选择上传文件超时".to_string())
        .and_then(|r| r.map_err(|_| "上传选择通道已取消".to_string()));
    // 无论成功、取消还是超时，都必须清理 ZmodemUploadStore，防止泄漏
    z_store.0.lock().await.remove(sid);
    let picked = picked_res?;

    let (filename, data) = match picked {
        Some(pair) => pair,
        None => {
            let _ = channel.data_bytes(zmodem::abort_seq()).await;
            let _ = app.emit("zmodem-status", serde_json::json!({ "sid": sid, "msg": "已取消 rz 上传" }));
            return Ok(());
        }
    };

    let _ = app.emit(
        "zmodem-status",
        serde_json::json!({ "sid": sid, "msg": format!("正在上传: {filename} ({} bytes)", data.len()) }),
    );
    let _ = app.emit(
        "zmodem-progress",
        serde_json::json!({
            "sid": sid, "mode": "upload", "name": filename,
            "done": 0, "total": data.len(), "pct": 0, "speed": 0
        }),
    );
    let mut reader = zmodem::ByteReader::new();
    let zfile_hdr = zmodem::encode_bin_header(zmodem::ZFILE, [0, 0, 0, 0]);
    let meta = format!("{filename}\0{} 0 0 0 0\0", data.len());
    let zfile_sub = zmodem::encode_bin_subpacket(meta.as_bytes(), zmodem::ZCRCW);

    let mut zfile_pkt = Vec::with_capacity(zfile_hdr.len() + zfile_sub.len());
    zfile_pkt.extend_from_slice(&zfile_hdr);
    zfile_pkt.extend_from_slice(&zfile_sub);
    channel.data_bytes(zfile_pkt.clone()).await.map_err(|e| format!("发送 ZFILE 失败: {e}"))?;
    log_event(db, "info", target_label, &format!("rz 已发送 ZFILE: {filename} ({} bytes)，等待服务器 ZRPOS", data.len()));

    // Wait for ZRPOS (with timeout + ZNAK/stale ZRINIT retry so we never hang!)
    let mut retries = 0u32;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let start_offset = loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            let _ = channel.data_bytes(zmodem::abort_seq()).await;
            return Err("等待服务器 ZRPOS 超时，已中止 rz 上传".to_string());
        }
        let hdr = match tokio::time::timeout(remaining, zmodem::read_header(&mut reader, channel)).await {
            Ok(Ok(h)) => h,
            Ok(Err(e)) => {
                let _ = channel.data_bytes(zmodem::abort_seq()).await;
                return Err(e);
            }
            Err(_) => {
                let _ = channel.data_bytes(zmodem::abort_seq()).await;
                return Err("等待服务器 ZRPOS 超时，已中止 rz 上传".to_string());
            }
        };
        log_event(
            db,
            "info",
            target_label,
            &format!("rz 握手收到帧: type={}, flags={:?}, crc32={}", hdr.frame_type, hdr.flags, hdr.is_crc32),
        );
        match hdr.frame_type {
            zmodem::ZRPOS => break zmodem::flags_to_u32(hdr.flags) as usize,
            zmodem::ZNAK => {
                retries += 1;
                if retries > 5 {
                    let _ = channel.data_bytes(zmodem::abort_seq()).await;
                    return Err("服务器连续返回 ZNAK，已中止 rz 上传".to_string());
                }
                channel.data_bytes(zfile_pkt.clone()).await.map_err(|e| format!("重发 ZFILE 失败: {e}"))?;
            }
            zmodem::ZRINIT => {
                // 服务器可能在用户选文件期间重发了多次 ZRINIT，重发一次 ZFILE 触发响应
                retries += 1;
                if retries == 2 || retries == 4 {
                    channel.data_bytes(zfile_pkt.clone()).await.map_err(|e| format!("重发 ZFILE 失败: {e}"))?;
                }
                if retries > 6 {
                    let _ = channel.data_bytes(zmodem::abort_seq()).await;
                    return Err("服务器未响应 ZFILE（持续返回 ZRINIT），已中止".to_string());
                }
            }
            zmodem::ZSKIP => {
                let zfin = zmodem::encode_hex_header(zmodem::ZFIN, [0, 0, 0, 0]);
                let _ = channel.data_bytes(zfin).await;
                return Err("服务器跳过了该文件（可能已存在同名文件，可尝试 rz -y）".to_string());
            }
            zmodem::ZABORT | zmodem::ZCAN => return Err("服务器取消了 rz 上传".to_string()),
            _ => continue,
        }
    };

    let zdata_hdr = zmodem::encode_bin_header(zmodem::ZDATA, zmodem::u32_to_flags(start_offset as u32));
    channel.data_bytes(zdata_hdr).await.map_err(|e| format!("发送 ZDATA 头失败: {e}"))?;

    let slice = if start_offset < data.len() { &data[start_offset..] } else { &[] };
    let total_size = data.len() as u64;
    let started = std::time::Instant::now();
    let mut last_emit = std::time::Instant::now();
    let mut sent = start_offset as u64;
    let _ = app.emit(
        "zmodem-progress",
        serde_json::json!({
            "sid": sid, "mode": "upload", "name": filename,
            "done": sent, "total": total_size,
            "pct": if total_size > 0 { ((sent as f64 / total_size as f64) * 100.0) as u32 } else { 0 },
            "speed": 0
        }),
    );
    let chunk_size = 1024usize;
    let total_chunks = (slice.len() + chunk_size - 1).max(1) / chunk_size;
    if slice.is_empty() {
        let sub = zmodem::encode_bin_subpacket(&[], zmodem::ZCRCE);
        channel.data_bytes(sub).await.map_err(|e| format!("发送空数据块失败: {e}"))?;
    } else {
        for (idx, chunk) in slice.chunks(chunk_size).enumerate() {
            let is_last = idx + 1 >= total_chunks;
            let end = if is_last { zmodem::ZCRCE } else { zmodem::ZCRCG };
            let sub = zmodem::encode_bin_subpacket(chunk, end);
            channel.data_bytes(sub).await.map_err(|e| format!("发送数据块失败: {e}"))?;
            sent += chunk.len() as u64;
            if is_last || last_emit.elapsed().as_millis() >= 100 {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let speed = ((sent.saturating_sub(start_offset as u64)) as f64 / elapsed) as u64;
                let pct = if total_size > 0 { ((sent as f64 / total_size as f64) * 100.0).min(100.0) as u32 } else { 100 };
                let _ = app.emit(
                    "zmodem-progress",
                    serde_json::json!({
                        "sid": sid, "mode": "upload", "name": filename,
                        "done": sent, "total": total_size, "pct": pct, "speed": speed,
                        "finished": is_last
                    }),
                );
                last_emit = std::time::Instant::now();
            }
        }
    }

    let zeof = zmodem::encode_bin_header(zmodem::ZEOF, zmodem::u32_to_flags(data.len() as u32));
    channel.data_bytes(zeof).await.map_err(|e| format!("发送 ZEOF 失败: {e}"))?;

    // Wait for ZRINIT then send ZFIN (with 10s timeout)
    let eof_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let remaining = eof_deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, zmodem::read_header(&mut reader, channel)).await {
            Ok(Ok(hdr)) if hdr.frame_type == zmodem::ZRINIT => break,
            Ok(Ok(hdr)) if hdr.frame_type == zmodem::ZFIN => break,
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    let zfin = zmodem::encode_hex_header(zmodem::ZFIN, [0, 0, 0, 0]);
    let _ = channel.data_bytes(zfin).await;
    // Wait briefly for server ZFIN and send "OO"
    if let Ok(Ok(hdr)) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        zmodem::read_header(&mut reader, channel),
    )
    .await
    {
        if hdr.frame_type == zmodem::ZFIN {
            let _ = channel.data_bytes(b"OO".to_vec()).await;
        }
    }
    log_event(db, "ok", target_label, &format!("rz 上传完成: {filename} ({} bytes)", data.len()));
    let _ = app.emit(
        "zmodem-uploaded",
        serde_json::json!({ "sid": sid, "name": filename, "size": data.len() }),
    );
    Ok(())
}

#[tauri::command]
async fn zmodem_provide_upload(
    id: String,
    filename: String,
    data: String,
    z_store: State<'_, ZmodemUploadStore>,
) -> Result<(), String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|e| format!("base64 解码失败: {e}"))?;
    if let Some(tx) = z_store.0.lock().await.remove(&id) {
        let _ = tx.send(Some((filename, bytes)));
    }
    Ok(())
}

#[tauri::command]
async fn zmodem_cancel_upload(id: String, z_store: State<'_, ZmodemUploadStore>) -> Result<(), String> {
    if let Some(tx) = z_store.0.lock().await.remove(&id) {
        let _ = tx.send(None);
    }
    Ok(())
}

/// 读取系统剪贴板文本（原生实现，绕过 WebView2 / Chromium 的剪贴板权限弹窗）。
#[tauri::command]
fn clipboard_read_text() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        return win_clipboard_read();
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste")
            .output()
            .map_err(|e| format!("读取剪贴板失败: {e}"))?;
        if !out.status.success() {
            return Err("pbpaste 执行失败".to_string());
        }
        return Ok(String::from_utf8_lossy(&out.stdout).to_string());
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        for (cmd, args) in [
            ("wl-paste", &["--no-newline"][..]),
            ("xclip", &["-o", "-selection", "clipboard"][..]),
            ("xsel", &["-ob"][..]),
        ] {
            if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
                if out.status.success() {
                    return Ok(String::from_utf8_lossy(&out.stdout).to_string());
                }
            }
        }
        Err("未找到可用的剪贴板工具（wl-paste/xclip/xsel）".to_string())
    }
}

/// 写入系统剪贴板文本（原生实现，Windows/macOS/Linux 通用）。
#[tauri::command]
fn clipboard_write_text(text: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return win_clipboard_write(&text);
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("写入剪贴板失败: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes()).map_err(|e| format!("写入剪贴板失败: {e}"))?;
        }
        let _ = child.wait();
        return Ok(());
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for (cmd, args) in [
            ("wl-copy", &[][..]),
            ("xclip", &["-i", "-selection", "clipboard"][..]),
            ("xsel", &["-ib"][..]),
        ] {
            if let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                if child.wait().map(|s| s.success()).unwrap_or(false) {
                    return Ok(());
                }
            }
        }
        Err("未找到可用的剪贴板工具（wl-copy/xclip/xsel）".to_string())
    }
}

#[cfg(target_os = "windows")]
fn win_open_clipboard() -> bool {
    extern "system" {
        fn OpenClipboard(hwnd: *mut std::ffi::c_void) -> i32;
    }
    for _ in 0..5 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    false
}

#[cfg(target_os = "windows")]
fn win_clipboard_read() -> Result<String, String> {
    const CF_UNICODETEXT: u32 = 13;
    extern "system" {
        fn CloseClipboard() -> i32;
        fn GetClipboardData(u_format: u32) -> *mut std::ffi::c_void;
        fn GlobalLock(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalSize(hmem: *mut std::ffi::c_void) -> usize;
        fn GlobalUnlock(hmem: *mut std::ffi::c_void) -> i32;
    }
    if !win_open_clipboard() {
        return Err("剪贴板正被其他程序占用".to_string());
    }
    let result = unsafe {
        let hdata = GetClipboardData(CF_UNICODETEXT);
        if hdata.is_null() {
            Ok(String::new())
        } else {
            let max_u16 = GlobalSize(hdata) / std::mem::size_of::<u16>();
            let ptr = GlobalLock(hdata) as *const u16;
            if ptr.is_null() || max_u16 == 0 {
                Ok(String::new())
            } else {
                let mut len = 0usize;
                while len < max_u16 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                GlobalUnlock(hdata);
                Ok(text)
            }
        }
    };
    unsafe { CloseClipboard(); }
    result
}

#[cfg(target_os = "windows")]
fn win_clipboard_write(text: &str) -> Result<(), String> {
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;
    extern "system" {
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(u_format: u32, hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut std::ffi::c_void;
        fn GlobalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalLock(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalUnlock(hmem: *mut std::ffi::c_void) -> i32;
    }
    if !win_open_clipboard() {
        return Err("剪贴板正被其他程序占用".to_string());
    }
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();
    let res = unsafe {
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            Err("分配剪贴板内存失败".to_string())
        } else {
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                GlobalFree(hmem);
                Err("锁定剪贴板内存失败".to_string())
            } else {
                std::ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
                GlobalUnlock(hmem);
                if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                    GlobalFree(hmem);
                    Err("写入剪贴板失败".to_string())
                } else {
                    Ok(())
                }
            }
        }
    };
    unsafe { CloseClipboard(); }
    res
}

#[tauri::command]
fn open_in_explorer(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()
            .map_err(|e| format!("打开资源管理器失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", "--", &path])
            .spawn()
            .map_err(|e| format!("在 Finder 中显示失败: {e}"))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let dir = std::path::Path::new(&path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from(&path));
        std::process::Command::new("xdg-open")
            .arg("--")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("打开文件管理器失败: {e}"))?;
    }
    Ok(())
}

/// 打开一个全新的 Termix 独立窗口。
#[tauri::command]
fn open_new_window() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
    #[cfg(target_os = "macos")]
    {
        // 若运行在 .app Bundle 内，优先使用 `open -n <.app>` 拉起独立实例，避免 Dock 异常
        if let Some(app_bundle) = exe
            .ancestors()
            .find(|p| p.extension().and_then(|s| s.to_str()) == Some("app"))
        {
            std::process::Command::new("open")
                .args(["-n", &app_bundle.to_string_lossy()])
                .spawn()
                .map_err(|e| format!("启动新窗口失败: {e}"))?;
            return Ok(());
        }
    }
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("启动新窗口失败: {e}"))?;
    Ok(())
}

// ---------- 主机簿 ----------

/// 检查主机是否已有凭据。
#[tauri::command]
fn host_has_secret(host_id: i64, state: State<'_, DbState>) -> bool {
    matches!(db_get_secret(&state, host_id), Ok(Some(_)))
}

/// 显式写入凭据。
#[tauri::command]
fn host_set_secret(
    host_id: i64,
    secret: String,
    state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<(), String> {
    if secret.is_empty() {
        db_delete_secret(&state, host_id);
    } else {
        db_set_secret(&state, &vault_state, host_id, &secret)?;
    }
    Ok(())
}

#[tauri::command]
fn host_list(state: State<'_, DbState>) -> Result<Vec<db::HostRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_hosts(&conn)
}

#[tauri::command]
fn host_save(
    mut input: db::HostInput,
    state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<i64, String> {
    input.tmux_session = ssh::sanitize_tmux_session_name(input.tmux_session.as_deref())?;
    let id = {
        let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
        db::save_host(&conn, &input)?
    };
    if let Some(secret) = input.secret.as_deref() {
        if secret.is_empty() {
            db_delete_secret(&state, id);
        } else {
            db_set_secret(&state, &vault_state, id, secret)?;
        }
    }
    Ok(id)
}

#[tauri::command]
async fn host_delete(
    id: i64,
    state: State<'_, DbState>,
    pf_store: State<'_, PfStore>,
) -> Result<(), String> {
    let deleted_pf_ids = {
        let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
        db::delete_host(&conn, id)?
    };
    if !deleted_pf_ids.is_empty() {
        let mut map = pf_store.0.lock().await;
        for pf_id in deleted_pf_ids {
            if let Some(handle) = map.remove(&pf_id) {
                handle.abort();
            }
        }
    }
    db_delete_secret(&state, id);
    Ok(())
}

#[tauri::command]
fn host_duplicate(id: i64, state: State<'_, DbState>) -> Result<i64, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::duplicate_host(&conn, id)
}

// ---------- Keychain ----------

#[tauri::command]
fn keychain_list(state: State<'_, DbState>) -> Result<Vec<db::KeychainRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_keychain(&conn)
}

#[tauri::command]
fn keychain_save(
    mut input: db::KeychainInput,
    state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<i64, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    if let Some(sec) = input.secret.as_deref() {
        if !sec.is_empty() {
            input.secret = Some(vault::maybe_encrypt(&conn, &vault_state, sec)?);
        }
    }
    db::save_keychain(&conn, &input)
}

#[tauri::command]
fn keychain_delete(id: i64, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::delete_keychain(&conn, id)
}

// ---------- Snippets ----------

#[tauri::command]
fn snippet_list(state: State<'_, DbState>) -> Result<Vec<db::SnippetRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_snippets(&conn)
}

#[tauri::command]
fn snippet_save(input: db::SnippetInput, state: State<'_, DbState>) -> Result<i64, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::save_snippet(&conn, &input)
}

#[tauri::command]
fn snippet_delete(id: i64, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::delete_snippet(&conn, id)
}

// ---------- Port Forwarding ----------

#[tauri::command]
fn pf_list(state: State<'_, DbState>) -> Result<Vec<db::PortForwardRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_port_forwards(&conn)
}

#[tauri::command]
fn pf_save(input: db::PortForwardInput, state: State<'_, DbState>) -> Result<i64, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::save_port_forward(&conn, &input)
}

#[tauri::command]
async fn pf_delete(
    id: i64,
    state: State<'_, DbState>,
    pf_store: State<'_, PfStore>,
) -> Result<(), String> {
    if let Some(h) = pf_store.0.lock().await.remove(&id) {
        h.abort();
    }
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::delete_port_forward(&conn, id)
}

#[tauri::command]
async fn pf_running(pf_store: State<'_, PfStore>) -> Result<Vec<i64>, String> {
    let map = pf_store.0.lock().await;
    Ok(map.keys().copied().collect())
}

#[tauri::command]
async fn pf_start(
    id: i64,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
    pf_store: State<'_, PfStore>,
) -> Result<(), String> {
    if pf_store.0.lock().await.contains_key(&id) {
        return Ok(());
    }
    let rule = {
        let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
        db::get_port_forward(&conn, id)?.ok_or_else(|| format!("转发规则 #{id} 不存在"))?
    };
    let db_shared = db_state.0.clone();
    let fwd_type = rule.fwd_type.as_str();

    let join = match fwd_type {
        "remote" => {
            if rule.remote_port == 0 || rule.local_port == 0 {
                return Err("请填写有效的远程监听端口与本地目标端口".into());
            }
            let rf_map: ssh::RemoteForwardMap = Arc::new(Mutex::new(HashMap::new()));
            let local_target = format!("{}:{}", rule.local_host, rule.local_port);
            rf_map
                .lock()
                .map_err(|_| "内部锁异常".to_string())?
                .insert(rule.remote_port as u32, local_target.clone());
            let session =
                extras::connect_saved_handle_rf(&db_shared, &vault_state, rule.host_id, rf_map.clone())
                    .await?;
            let bound_port = session
                .0
                .tcpip_forward(rule.remote_host.clone(), rule.remote_port as u32)
                .await
                .map_err(|e| format!("远程端口转发请求失败 ({}:{}): {e}", rule.remote_host, rule.remote_port))?;
            if bound_port != rule.remote_port as u32 && bound_port != 0 {
                rf_map
                    .lock()
                    .map_err(|_| "内部锁异常".to_string())?
                    .insert(bound_port, local_target.clone());
            }
            let target_desc = format!("远程 {}:{} -> 本地 {}", rule.remote_host, rule.remote_port, local_target);
            log_event(&db_shared, "ok", &target_desc, &format!("远程端口转发 (-R) 已启动 ({})", rule.label));
            let rhost = rule.remote_host.clone();
            tauri::async_runtime::spawn(async move {
                // 保持 SSH 会话存活，直到 pf_stop abort 该任务
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    if session.0.is_closed() {
                        break;
                    }
                }
                let _ = session.0.cancel_tcpip_forward(rhost, bound_port).await;
                drop(session.1);
            })
        }
        "dynamic" => {
            let bind_addr = format!("{}:{}", rule.local_host, rule.local_port);
            let listener = tokio::net::TcpListener::bind(&bind_addr)
                .await
                .map_err(|e| format!("绑定本地 SOCKS5 端口 {bind_addr} 失败: {e}"))?;
            let target_desc = format!("SOCKS5 {bind_addr}");
            let session = extras::connect_saved_handle(&db_shared, &vault_state, rule.host_id).await?;
            log_event(&db_shared, "ok", &target_desc, &format!("动态 SOCKS5 代理 (-D) 已启动 ({})", rule.label));
            let handle = Arc::new(TokioMutex::new(session));
            let local_host = rule.local_host.clone();
            let local_port = rule.local_port as u32;
            tauri::async_runtime::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((mut tcp, _)) => {
                            let h = handle.clone();
                            let lh = local_host.clone();
                            let db_c = db_shared.clone();
                            let td = target_desc.clone();
                            tokio::spawn(async move {
                                let (dest_host, dest_port) = match extras::read_socks5_connect_request(&mut tcp).await {
                                    Ok(v) => v,
                                    Err(_) => return,
                                };
                                let ch = {
                                    let guard = h.lock().await;
                                    guard
                                        .0
                                        .channel_open_direct_tcpip(dest_host, dest_port as u32, lh, local_port)
                                        .await
                                };
                                match ch {
                                    Ok(channel) => {
                                        if tokio::io::AsyncWriteExt::write_all(
                                            &mut tcp,
                                            &[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0],
                                        )
                                        .await
                                        .is_ok()
                                        {
                                            let mut stream = channel.into_stream();
                                            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                                        }
                                    }
                                    Err(e) => {
                                        let _ = tokio::io::AsyncWriteExt::write_all(
                                            &mut tcp,
                                            &[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0],
                                        )
                                        .await;
                                        log_event(&db_c, "error", &td, &format!("SOCKS5 转发失败: {e}"));
                                    }
                                }
                            });
                        }
                        Err(_) => break,
                    }
                }
            })
        }
        _ => {
            let bind_addr = format!("{}:{}", rule.local_host, rule.local_port);
            let listener = tokio::net::TcpListener::bind(&bind_addr)
                .await
                .map_err(|e| format!("绑定本地端口 {bind_addr} 失败: {e}"))?;
            let target_desc = format!("{} -> {}:{}", bind_addr, rule.remote_host, rule.remote_port);
            let session = extras::connect_saved_handle(&db_shared, &vault_state, rule.host_id).await?;
            log_event(&db_shared, "ok", &target_desc, &format!("本地端口转发 (-L) 已启动 ({})", rule.label));

            let remote_host = rule.remote_host.clone();
            let remote_port = rule.remote_port as u32;
            let local_host = rule.local_host.clone();
            let local_port = rule.local_port as u32;
            let handle = Arc::new(TokioMutex::new(session));
            tauri::async_runtime::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((mut tcp, _)) => {
                            let h = handle.clone();
                            let rh = remote_host.clone();
                            let lh = local_host.clone();
                            let db_c = db_shared.clone();
                            let td = target_desc.clone();
                            tokio::spawn(async move {
                                let ch = {
                                    let guard = h.lock().await;
                                    guard.0.channel_open_direct_tcpip(rh, remote_port, lh, local_port).await
                                };
                                match ch {
                                    Ok(channel) => {
                                        let mut stream = channel.into_stream();
                                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                                    }
                                    Err(e) => {
                                        log_event(&db_c, "error", &td, &format!("打开转发通道失败: {e}"));
                                    }
                                }
                            });
                        }
                        Err(_) => break,
                    }
                }
            })
        }
    };
    let mut pf_map = pf_store.0.lock().await;
    if pf_map.contains_key(&id) {
        join.abort();
        return Ok(());
    }
    pf_map.insert(id, join);
    Ok(())
}

#[tauri::command]
async fn pf_stop(
    id: i64,
    db_state: State<'_, DbState>,
    pf_store: State<'_, PfStore>,
) -> Result<(), String> {
    if let Some(h) = pf_store.0.lock().await.remove(&id) {
        h.abort();
        log_event(&db_state.0, "info", &format!("PF #{id}"), "端口转发已停止");
    }
    Ok(())
}

// ---------- Remote File Browser (SSH exec, lightweight SFTP view) ----------

#[tauri::command]
async fn ssh_exec_once(
    host_id: i64,
    command: String,
    db_state: State<'_, DbState>,
    vault_state: State<'_, vault::VaultState>,
) -> Result<String, String> {
    if command.contains('\0') {
        return Err("命令包含非法空字节".to_string());
    }
    let (handle, _keepers) = extras::connect_saved_handle(&db_state.0, &vault_state, host_id).await?;
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 exec 通道失败: {e}"))?;
    channel
        .exec(true, command.as_str())
        .await
        .map_err(|e| format!("执行命令失败: {e}"))?;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let read_res = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
    })
    .await;
    drop(handle);
    if read_res.is_err() {
        return Err("远程命令执行超时（30s）".to_string());
    }
    if out.is_empty() && !err.is_empty() {
        return Err(String::from_utf8_lossy(&err).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out).to_string())
}

// ---------- Logs ----------

#[tauri::command]
fn logs_list(limit: Option<i64>, state: State<'_, DbState>) -> Result<Vec<db::LogRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_logs(&conn, limit.unwrap_or(200))
}

#[tauri::command]
fn logs_clear(state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::clear_logs(&conn)
}

// ---------- Settings ----------

#[tauri::command]
fn settings_get_all(state: State<'_, DbState>) -> Result<HashMap<String, String>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    let mut map = db::get_all_settings(&conn)?;
    // 不向前端暴露 vault 内部元数据（盐值、校验密文）
    map.retain(|k, _| !k.starts_with("vault_"));
    Ok(map)
}

#[tauri::command]
fn settings_set(key: String, value: String, state: State<'_, DbState>) -> Result<(), String> {
    if key.starts_with("vault_") {
        return Err("不允许通过通用设置接口修改加密元数据".to_string());
    }
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::set_setting(&conn, &key, &value)
}

// ---------- Groups ----------

#[tauri::command]
fn group_list(state: State<'_, DbState>) -> Result<Vec<String>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_groups(&conn)
}

#[tauri::command]
fn group_create(name: String, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::create_group(&conn, &name)
}

#[tauri::command]
fn group_rename(old_name: String, new_name: String, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::rename_group(&conn, &old_name, &new_name)
}

#[tauri::command]
fn group_delete(name: String, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::delete_group(&conn, &name)
}

// ---------- known_hosts 管理 ----------

#[tauri::command]
fn known_hosts_list_v2(state: State<'_, DbState>) -> Result<Vec<db::KnownHostRecord>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::list_known_hosts(&conn)
}

#[tauri::command]
fn known_hosts_list(state: State<'_, DbState>) -> Result<Vec<(String, String)>, String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    let mut stmt = conn
        .prepare("SELECT target, fingerprint FROM known_hosts ORDER BY target")
        .map_err(|e| format!("查询 known_hosts 失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("查询 known_hosts 失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取 known_hosts 失败: {e}"))
}

#[tauri::command]
fn term_log_status(store: State<'_, term_log::TermLogStore>) -> term_log::TermLogStatus {
    store.status()
}

#[tauri::command]
fn term_log_update_config(
    enabled: bool,
    max_mb: u64,
    store: State<'_, term_log::TermLogStore>,
    db_state: State<'_, DbState>,
) -> Result<term_log::TermLogStatus, String> {
    let status = store.update_config(enabled, max_mb)?;
    let conn = db_state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    db::set_setting(
        &conn,
        term_log::SETTING_AUTO_LOG_ENABLED,
        if status.enabled { "true" } else { "false" },
    )?;
    db::set_setting(
        &conn,
        term_log::SETTING_AUTO_LOG_MAX_MB,
        &status.max_mb.to_string(),
    )?;
    Ok(status)
}

#[tauri::command]
fn term_log_clear(store: State<'_, term_log::TermLogStore>) -> Result<usize, String> {
    store.clear_all()
}

#[tauri::command]
fn term_log_open_dir(store: State<'_, term_log::TermLogStore>) -> Result<(), String> {
    let dir = store.dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn known_host_delete(target: String, state: State<'_, DbState>) -> Result<(), String> {
    let conn = state.0.lock().map_err(|_| "数据库被锁定".to_string())?;
    conn.execute("DELETE FROM known_hosts WHERE target = ?1", rusqlite::params![target])
        .map_err(|e| format!("删除 known_hosts 记录失败: {e}"))?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let pending_launch = match bastion::parse_args(&raw_args) {
        bastion::ParseResult::GuiMode { warnings } => {
            for w in warnings {
                eprintln!("[termix] {w}");
            }
            None
        }
        bastion::ParseResult::Connect(req) => {
            eprintln!("[termix] 堡垒机拉起: {}", req.redacted_summary());
            for w in &req.warnings {
                eprintln!("[termix] 警告: {w}");
            }
            Some(req)
        }
        bastion::ParseResult::Error { code, message, .. } => {
            eprintln!("[termix] 参数错误 (exit {code}): {message}");
            std::process::exit(code);
        }
    };

    tauri::Builder::default()
        .setup(|app| {
            // 数据库放在应用数据目录：
            //   Windows: %APPDATA%/com.termix.app/hosts.db
            //   macOS:   ~/Library/Application Support/com.termix.app/hosts.db
            //   Linux:   $XDG_DATA_HOME/com.termix.app/hosts.db (默认 ~/.local/share/com.termix.app/hosts.db)
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            let db_path = dir.join("hosts.db");
            let conn = db::init(&db_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // 收紧 SQLite 库及 WAL/SHM 伴随文件权限（仅当前用户可读写）
                let _ = std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600));
                for suffix in ["-wal", "-shm"] {
                    let companion = dir.join(format!("hosts.db{suffix}"));
                    if companion.exists() {
                        let _ = std::fs::set_permissions(&companion, std::fs::Permissions::from_mode(0o600));
                    }
                }
            }
            let (auto_log_enabled, auto_log_max_mb) = match db::get_all_settings(&conn) {
                Ok(map) => (
                    term_log::parse_enabled_setting(
                        map.get(term_log::SETTING_AUTO_LOG_ENABLED).map(String::as_str),
                    ),
                    term_log::parse_max_mb_setting(
                        map.get(term_log::SETTING_AUTO_LOG_MAX_MB).map(String::as_str),
                    ),
                ),
                Err(_) => (
                    term_log::DEFAULT_AUTO_LOG_ENABLED,
                    term_log::DEFAULT_AUTO_LOG_MAX_MB,
                ),
            };
            let log_store =
                term_log::TermLogStore::new(dir.join("logs"), auto_log_enabled, auto_log_max_mb);
            app.manage(log_store);
            app.manage(DbState(Arc::new(Mutex::new(conn))));
            Ok(())
        })
        .manage(PendingLaunch(Mutex::new(pending_launch)))
        .manage(vault::VaultState::default())
        .manage(SessionStore(Arc::new(TokioMutex::new(HashMap::new()))))
        .manage(SessionReadyStore(Arc::new(TokioMutex::new(HashMap::new()))))
        .manage(MonitorStore::default())
        .manage(PfStore(Arc::new(TokioMutex::new(HashMap::new()))))
        .manage(ZmodemUploadStore(Arc::new(TokioMutex::new(HashMap::new()))))
        .manage(SftpCancelStore(Arc::new(TokioMutex::new(HashMap::new()))))
        .manage(AuthPromptStore::default())
        .invoke_handler(tauri::generate_handler![
            platform_info,
            ssh_agent_status,
            ssh_auth_prompt_respond,
            ssh_config_preview,
            save_terminal_log,
            term_log_status,
            term_log_update_config,
            term_log_clear,
            term_log_open_dir,
            sftp_list,
            sftp_read_preview,
            sftp_read_text,
            sftp_save_text,
            sftp_mkdir,
            sftp_rename,
            sftp_remove,
            sftp_chmod,
            sftp_download,
            sftp_upload,
            sftp_cancel_transfer,
            monitor_sample,
            ops_inspect,
            backup_export,
            backup_import,
            app_version_info,
            check_for_updates,
            open_external_url,
            clipboard_read_text,
            clipboard_write_text,
            vault_status,
            vault_enable,
            vault_unlock,
            vault_lock,
            vault_change_password,
            vault_disable,
            bastion_pending_info,
            bastion_connect_pending,
            ssh_connect,
            ssh_connect_saved,
            ssh_attach,
            ssh_write,
            ssh_resize,
            ssh_disconnect,
            local_cmd_open,
            ssh_exec_once,
            zmodem_provide_upload,
            zmodem_cancel_upload,
            open_in_explorer,
            open_new_window,
            host_list,
            host_save,
            host_delete,
            host_duplicate,
            host_has_secret,
            host_set_secret,
            keychain_list,
            keychain_save,
            keychain_delete,
            snippet_list,
            snippet_save,
            snippet_delete,
            pf_list,
            pf_save,
            pf_delete,
            pf_start,
            pf_stop,
            pf_running,
            logs_list,
            logs_clear,
            settings_get_all,
            settings_set,
            group_list,
            group_create,
            group_rename,
            group_delete,
            known_hosts_list,
            known_hosts_list_v2,
            known_host_delete
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ssh_config_handles_entries_and_wildcards() {
        let sample = r#"
# global default
Host *
    ServerAliveInterval 60

Host prod web1
    HostName 10.0.0.10
    User deploy
    Port 2222
    IdentityFile ~/.ssh/id_ed25519

Host staging
    HostName 10.0.0.20
"#;
        let items = parse_ssh_config(sample);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "prod");
        assert_eq!(items[0].hostname, "10.0.0.10");
        assert_eq!(items[0].username, "deploy");
        assert_eq!(items[0].port, 2222);
        assert_eq!(items[0].key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(items[1].label, "web1");
        assert_eq!(items[2].label, "staging");
        assert_eq!(items[2].username, "root");
        assert_eq!(items[2].port, 22);
    }
}
