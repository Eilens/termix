//! 集成测试：在本地起 russh 测试服务器，验证 M2 核心链路。
//!
//! 1. 密码认证 + PTY + shell + 回显
//! 2. TOFU：首次连接记录指纹；已记录且一致放行
//! 3. 指纹变化 → 拒绝连接（防中间人）
//! 4. 错误密码 → 认证被拒
//! 5. 主机簿 CRUD（db 模块）
//! 6. keyring 凭据读写删（测试条目，用后即删）

use russh::server::{self, Auth, Msg, Session as ServerSession};
use russh::server::Server as _;
use russh::{Channel, ChannelId, ChannelMsg};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use termix_lib::ssh::{
    list_agent_keys, try_auth_with_agent, Auth as ClientAuth, AuthPromptCb, AuthPromptItem,
    ClientHandler, SshSession,
};

const TEST_USER: &str = "tester";
const TEST_PASS: &str = "correct-pass-123";
const TEST_OTP: &str = "654321";

/* ---------- 测试服务器 ---------- */

#[derive(Clone)]
struct TestServer {
    port: u16,
    forwarded: Option<ChannelId>,
    events: Arc<Mutex<Vec<&'static str>>>,
    allowed_pubkey: Option<russh::keys::PublicKey>,
    mfa_round: u8,
    try_open_agent: bool,
    agent_open_rejected: Arc<std::sync::atomic::AtomicBool>,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _addr: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == TEST_USER && password == TEST_PASS {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::Reject {
                proceed_with_methods: None,
                partial_success: false,
            })
        }
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if user == TEST_USER {
            if let Some(ref allowed) = self.allowed_pubkey {
                if key.public_key.key_data() == allowed.key_data() {
                    self.events.lock().await.push("auth_publickey_ok");
                    return Ok(Auth::Accept);
                }
            }
        }
        Ok(Auth::reject())
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if user != TEST_USER {
            return Ok(Auth::reject());
        }
        match self.mfa_round {
            0 => {
                // RFC 4256: 第 1 轮返回空 prompts 提示帧，客户端应自动应答不阻塞用户
                self.mfa_round = 1;
                Ok(Auth::Partial {
                    name: Cow::Borrowed("MFA Banner"),
                    instructions: Cow::Borrowed("Welcome to 2FA SSH"),
                    prompts: Cow::Borrowed(&[]),
                })
            }
            1 => {
                // 确认空 prompts 应答收到，再发送密码（隐藏）+ OTP（回显）两项提示
                let answers: Vec<_> = response.map(|r| r.collect()).unwrap_or_default();
                if !answers.is_empty() {
                    return Ok(Auth::reject());
                }
                self.mfa_round = 2;
                Ok(Auth::Partial {
                    name: Cow::Borrowed("MFA Verification"),
                    instructions: Cow::Borrowed("Enter password and 6-digit OTP"),
                    prompts: Cow::Borrowed(&[
                        (Cow::Borrowed("Password: "), false),
                        (Cow::Borrowed("OTP Code: "), true),
                    ]),
                })
            }
            _ => {
                let answers: Vec<String> = response
                    .map(|r| r.map(|b| String::from_utf8_lossy(&b).to_string()).collect())
                    .unwrap_or_default();
                if answers.len() == 2 && answers[0] == TEST_PASS && answers[1] == TEST_OTP {
                    self.events.lock().await.push("auth_ki_ok");
                    Ok(Auth::Accept)
                } else {
                    Ok(Auth::reject())
                }
            }
        }
    }

    async fn agent_request(
        &mut self,
        channel: ChannelId,
        session: &mut ServerSession,
    ) -> Result<bool, Self::Error> {
        self.events.lock().await.push("agent_request");
        session.channel_success(channel)?;
        Ok(true)
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _origin: &str,
        _origin_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        // 测试隧道只允许回连此测试服务器。
        assert_eq!((host, port), ("127.0.0.1", self.port as u32));
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        self.forwarded = Some(channel.id());
        self.events.lock().await.push("direct-tcpip");
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
        });
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.events.lock().await.push("pty_request");
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.events.lock().await.push("shell_request");
        session.channel_success(channel)?;
        if self.try_open_agent {
            let rejected = self.agent_open_rejected.clone();
            let handle = session.handle();
            tokio::spawn(async move {
                match handle.channel_open_agent().await {
                    Ok(_) => rejected.store(false, std::sync::atomic::Ordering::SeqCst),
                    Err(_) => rejected.store(true, std::sync::atomic::Ordering::SeqCst),
                }
            });
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if self.forwarded == Some(channel) { return Ok(()); }
        let mut echo = b"ECHO:".to_vec();
        echo.extend_from_slice(data);
        session.data(channel, echo)?;
        Ok(())
    }
}

/* ---------- 测试辅助 ---------- */

struct TestRig {
    port: u16,
    db_path: std::path::PathBuf,
    db: Arc<std::sync::Mutex<rusqlite::Connection>>,
    events: Arc<Mutex<Vec<&'static str>>>,
    agent_open_rejected: Arc<std::sync::atomic::AtomicBool>,
}

impl TestRig {
    async fn start() -> Self {
        Self::start_with_opts(None, false).await
    }

    async fn start_with_opts(
        allowed_pubkey: Option<russh::keys::PublicKey>,
        try_open_agent: bool,
    ) -> Self {
        let key = russh::keys::PrivateKey::random(
            &mut rand::rng(),
            russh::keys::Algorithm::Ed25519,
        )
        .expect("生成测试服务器密钥失败");
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::from_millis(50),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            ..Default::default()
        });
        let socket = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let events_for_task = events.clone();
        let agent_open_rejected = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rejected_for_task = agent_open_rejected.clone();

        tokio::spawn(async move {
            let mut sh = TestServer {
                events: events_for_task,
                port,
                forwarded: None,
                allowed_pubkey,
                mfa_round: 0,
                try_open_agent,
                agent_open_rejected: rejected_for_task,
            };
            let server = sh.run_on_socket(config, &socket);
            let _ = server.await;
        });
        // 等服务器就绪
        tokio::time::sleep(Duration::from_millis(300)).await;

        let db_path = std::env::temp_dir().join(format!(
            "termix-test-{}-{:?}.db",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        let conn = termix_lib::db::init(&db_path).unwrap();
        Self {
            port,
            db_path,
            db: Arc::new(std::sync::Mutex::new(conn)),
            events,
            agent_open_rejected,
        }
    }

    /// 发起一次客户端连接（走应用的 SshSession::connect 全流程）。
    async fn connect(&self, password: &str) -> Result<SshSession, String> {
        SshSession::connect(
            self.db.clone(),
            "127.0.0.1",
            self.port,
            TEST_USER,
            &ClientAuth::Password { password: password.to_string() },
        )
        .await
    }

    /// 连接并要求成功（绕开 expect 的 Debug 限制）。
    async fn must_connect(&self, password: &str) -> SshSession {
        match self.connect(password).await {
            Ok(s) => s,
            Err(e) => panic!("连接应成功但失败了: {e}"),
        }
    }

    /// 连接并要求失败，返回错误信息。
    async fn must_fail(&self, password: &str) -> String {
        match self.connect(password).await {
            Ok(_) => panic!("连接应失败但成功了"),
            Err(e) => e,
        }
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_file(&self.db_path);
    }
}

/* ---------- 用例 ---------- */

#[tokio::test]
async fn saved_host_connects_through_two_jumps() {
    use termix_lib::{db, extras, vault};
    let rig = TestRig::start().await;
    let mut jump_host_id = None;
    {
        let conn = rig.db.lock().unwrap();
        for label in ["gateway", "middle", "target"] {
            let id = db::save_host(&conn, &db::HostInput {
                id: None, label: label.into(), hostname: "127.0.0.1".into(),
                username: TEST_USER.into(), port: rig.port, group_name: "test".into(),
                auth_type: "password".into(), secret: None, key_path: None, jump_host_id, forward_agent: false, tmux_session: None,
            }).unwrap();
            db::set_secret(&conn, id, TEST_PASS).unwrap();
            jump_host_id = Some(id);
        }
    }
    let vault = vault::VaultState::default();
    let (handle, keepers) = tokio::time::timeout(Duration::from_secs(10),
        extras::connect_saved_handle(&rig.db, &vault, jump_host_id.unwrap()))
        .await.unwrap().unwrap();
    assert_eq!(keepers.len(), 2);
    assert_eq!(rig.events.lock().await.iter().filter(|&&e| e == "direct-tcpip").count(), 2);
    let _pty = SshSession::open_pty_on_handle(handle, None).await.unwrap();
    rig.cleanup();
}

/// 1. 密码认证 + PTY + shell + 数据回显 + resize；2. TOFU 首次记录 + 二次放行。
#[tokio::test]
async fn test_password_auth_pty_echo_and_tofu() {
    let rig = TestRig::start().await;

    // 首次连接：TOFU，known_hosts 尚无记录 → 应成功并记录指纹
    let mut session = rig.must_connect(TEST_PASS).await;
    println!("[OK] 首次连接成功（密码认证通过）");

    // PTY 与 shell 请求都被服务端接受（请求是 fire-and-forget，轮询等服务端回调）
    async fn wait_event(rig: &TestRig, name: &str) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if rig.events.lock().await.contains(&name) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("等待服务端事件 {name} 超时"));
    }
    wait_event(&rig, "pty_request").await;
    wait_event(&rig, "shell_request").await;
    println!("[OK] PTY + shell 请求均被服务端接受");

    // TOFU：known_hosts 已记录指纹
    let fp = termix_lib::db::known_fingerprint(
        &rig.db.lock().unwrap(),
        &format!("127.0.0.1:{}", rig.port),
    )
    .unwrap()
    .expect("known_hosts 应已记录指纹");
    assert!(fp.starts_with("SHA256:"), "指纹格式异常: {fp}");
    println!("[OK] TOFU 已记录指纹: {}…", &fp[..20.min(fp.len())]);

    // 数据回显
    let mut channel = session.channel.take().expect("应持有 channel");
    let _ = channel.data_bytes(b"ping-m2".to_vec()).await;
    let echoed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    let text = String::from_utf8_lossy(&data);
                    if text.contains("ping-m2") {
                        return text.to_string();
                    }
                }
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            }
        }
        String::new()
    })
    .await
    .expect("等待回显超时");
    assert!(echoed.starts_with("ECHO:ping-m2"), "回显内容异常: {echoed}");
    println!("[OK] 数据回显: {echoed}");

    // resize 无异常
    let _ = channel.window_change(120, 40, 0, 0).await;
    println!("[OK] resize 指令已发送");

    // 指纹一致 → 二次连接放行
    drop(channel);
    drop(session);
    let session2 = rig.must_connect(TEST_PASS).await;
    drop(session2);
    println!("[OK] 指纹一致二次连接放行");

    rig.cleanup();
}

/// 3. 指纹变化 → 拒绝连接。
#[tokio::test]
async fn test_tofu_rejects_changed_fingerprint() {
    let rig = TestRig::start().await;

    // 模拟 known_hosts 已有一条伪造指纹
    let target = format!("127.0.0.1:{}", rig.port);
    termix_lib::db::record_fingerprint(&rig.db.lock().unwrap(), &target, "SHA256:F3k3F3k3")
        .unwrap();

    let err = rig.must_fail(TEST_PASS).await;
    assert!(err.contains("指纹发生变化"), "错误信息应说明指纹变化: {err}");
    assert!(err.contains("SHA256:F3k3F3k3"), "应展示原指纹: {err}");
    println!("[OK] 指纹变化已拒绝: {}", err.lines().next().unwrap());

    rig.cleanup();
}

/// 4. 错误密码 → 认证被拒。
#[tokio::test]
async fn test_wrong_password_rejected() {
    let rig = TestRig::start().await;

    let err = rig.must_fail("wrong-password").await;
    assert!(err.contains("认证被服务器拒绝"), "错误信息应说明认证被拒: {err}");
    println!("[OK] 错误密码已拒绝: {err}");

    // 握手（含 TOFU 记录）发生在认证之前，指纹仍应被记录
    let fp = termix_lib::db::known_fingerprint(
        &rig.db.lock().unwrap(),
        &format!("127.0.0.1:{}", rig.port),
    )
    .unwrap();
    assert!(fp.is_some(), "认证失败但 TOFU 指纹应已记录（握手已完成）");

    rig.cleanup();
}

/// 5. 主机簿 CRUD。
#[test]
fn test_hostbook_crud() {
    let db_path = std::env::temp_dir().join(format!(
        "termix-crud-{}-{:?}.db",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    let conn = termix_lib::db::init(&db_path).unwrap();

    let input = termix_lib::db::HostInput {
        id: None,
        label: "生产机".into(),
        group_name: "生产".into(),
        hostname: "192.0.2.10".into(),
        port: 2222,
        username: "deploy".into(),
        auth_type: "password".into(),
        key_path: None,
        jump_host_id: None,
        forward_agent: false,
        tmux_session: None,
        secret: Some("never-stored-here".into()),
    };
    let id = termix_lib::db::save_host(&conn, &input).unwrap();
    assert!(id > 0);
    println!("[OK] 新增主机 id={id}");

    let got = termix_lib::db::get_host(&conn, id).unwrap().unwrap();
    assert_eq!(got.label, "生产机");
    assert_eq!(got.group_name, "生产");
    assert_eq!(got.hostname, "192.0.2.10");
    assert_eq!(got.port, 2222);

    let list = termix_lib::db::list_hosts(&conn).unwrap();
    assert_eq!(list.len(), 1);
    println!("[OK] 查询主机: {} 条", list.len());

    let updated = termix_lib::db::HostInput {
        id: Some(id),
        label: "生产机改名".into(),
        group_name: "生产".into(),
        hostname: "192.0.2.11".into(),
        port: 22,
        username: "deploy".into(),
        auth_type: "key".into(),
        key_path: Some("/path/to/key".into()),
        jump_host_id: None,
        forward_agent: true,
        tmux_session: Some("ops-main".into()),
        secret: None,
    };
    termix_lib::db::save_host(&conn, &updated).unwrap();
    let got2 = termix_lib::db::get_host(&conn, id).unwrap().unwrap();
    assert_eq!(got2.label, "生产机改名");
    assert_eq!(got2.hostname, "192.0.2.11");
    assert_eq!(got2.key_path.as_deref(), Some("/path/to/key"));
    assert_eq!(got2.forward_agent, true);
    assert_eq!(got2.tmux_session.as_deref(), Some("ops-main"));
    println!("[OK] 更新主机生效");

    termix_lib::db::delete_host(&conn, id).unwrap();
    assert!(termix_lib::db::get_host(&conn, id).unwrap().is_none());
    println!("[OK] 删除主机生效");

    drop(conn);
    let _ = std::fs::remove_file(&db_path);
}

/// 6. 本地 SQLite secrets 凭据写入/读取/删除（测试数据库，用后删除）。
#[test]
fn test_db_secret_roundtrip() {
    let db_path = std::env::temp_dir().join(format!(
        "termix-secret-{}-{:?}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let conn = termix_lib::db::init(&db_path).unwrap();

    termix_lib::db::set_secret(&conn, 42, "s3cret-value").unwrap();
    assert_eq!(termix_lib::db::get_secret(&conn, 42).unwrap().as_deref(), Some("s3cret-value"));
    println!("[OK] SQLite 写入并读回凭据");

    termix_lib::db::delete_secret(&conn, 42);
    assert!(termix_lib::db::get_secret(&conn, 42).unwrap().is_none());
    println!("[OK] SQLite 删除凭据后查无此项");

    drop(conn);
    let _ = std::fs::remove_file(&db_path);
}

/* ---------- 新增认证与转发端到端测试 ---------- */

/// 真实多轮 Keyboard-Interactive / MFA 端到端测试：
/// 1) 第 1 轮空 prompts Banner 自动应答不打扰用户；
/// 2) 第 2 轮 Password (echo=false) + OTP (echo=true) 正确提交 → 登录成功并回显；
/// 3) 错误 OTP → 被服务器拒绝；
/// 4) 用户取消（返回 None）→ 立即报错中止。
#[tokio::test]
async fn test_keyboard_interactive_multi_round_mfa_and_cancel() {
    let rig = TestRig::start().await;
    let prompt_calls = Arc::new(Mutex::new(Vec::<(String, String, Vec<(String, bool)>)>::new()));

    // 成功路径
    let calls_ok = prompt_calls.clone();
    let cb_ok: AuthPromptCb = Arc::new(move |name, instructions, items: Vec<AuthPromptItem>| {
        let calls = calls_ok.clone();
        Box::pin(async move {
            calls.lock().await.push((
                name,
                instructions,
                items.into_iter().map(|i| (i.prompt, i.echo)).collect(),
            ));
            Some(vec![TEST_PASS.to_string(), TEST_OTP.to_string()])
        })
    });
    let handle = SshSession::connect_raw_with_all(
        rig.db.clone(),
        "127.0.0.1",
        rig.port,
        TEST_USER,
        &ClientAuth::KeyboardInteractive,
        None,
        false,
        Some(cb_ok),
    )
    .await
    .expect("MFA 认证应成功");
    let mut sess = SshSession::open_pty_on_handle_with_agent(handle, None, false)
        .await
        .expect("MFA 会话打开 PTY 应成功");
    let mut channel = sess.channel.take().unwrap();
    let _ = channel.data_bytes(b"mfa-ok".to_vec()).await;
    let echoed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    let text = String::from_utf8_lossy(&data);
                    if text.contains("mfa-ok") {
                        return text.to_string();
                    }
                }
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            }
        }
        String::new()
    })
    .await
    .expect("MFA 回显超时");
    assert!(echoed.starts_with("ECHO:mfa-ok"), "回显异常: {echoed}");
    let captured = prompt_calls.lock().await;
    assert_eq!(captured.len(), 1, "空 prompts banner 轮次不应触发弹窗");
    assert_eq!(captured[0].0, "MFA Verification");
    assert_eq!(
        captured[0].2,
        vec![
            ("Password: ".to_string(), false),
            ("OTP Code: ".to_string(), true),
        ]
    );
    drop(captured);
    assert!(rig.events.lock().await.contains(&"auth_ki_ok"));
    drop(channel);
    drop(sess);

    // 错误 OTP → 拒绝
    let cb_wrong: AuthPromptCb = Arc::new(|_, _, _| {
        Box::pin(async { Some(vec![TEST_PASS.to_string(), "000000".to_string()]) })
    });
    let err_wrong = SshSession::connect_raw_with_all(
        rig.db.clone(),
        "127.0.0.1",
        rig.port,
        TEST_USER,
        &ClientAuth::KeyboardInteractive,
        None,
        false,
        Some(cb_wrong),
    )
    .await
    .err()
    .expect("错误 OTP 应被拒绝");
    assert!(err_wrong.contains("拒绝"), "错误信息异常: {err_wrong}");

    // 用户取消 → 立即返回取消错误
    let cb_cancel: AuthPromptCb = Arc::new(|_, _, _| Box::pin(async { None }));
    let err_cancel = SshSession::connect_raw_with_all(
        rig.db.clone(),
        "127.0.0.1",
        rig.port,
        TEST_USER,
        &ClientAuth::KeyboardInteractive,
        None,
        false,
        Some(cb_cancel),
    )
    .await
    .err()
    .expect("取消应报错");
    assert!(err_cancel.contains("取消"), "错误信息异常: {err_cancel}");

    rig.cleanup();
}

/// SSH Agent 转发（-A）端到端测试：
/// - 默认（false）：不发 auth-agent-req，且服务端主动发起 channel_open_agent 会被客户端拒绝；
/// - 开启（true）：auth-agent-req 在 shell_request 之前送达服务端。
#[tokio::test]
async fn test_agent_forward_opt_in_and_default_reject() {
    // Case A: 默认关闭
    let rig_off = TestRig::start_with_opts(None, true).await;
    let h_off = SshSession::connect_raw_with_options(
        rig_off.db.clone(),
        "127.0.0.1",
        rig_off.port,
        TEST_USER,
        &ClientAuth::Password { password: TEST_PASS.to_string() },
        None,
        false,
    )
    .await
    .unwrap();
    let _s_off = SshSession::open_pty_on_handle_with_agent(h_off, None, false)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if rig_off.agent_open_rejected.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("默认关闭 Agent 转发时，服务端发起 channel_open_agent 应被拒绝");
    assert!(
        !rig_off.events.lock().await.contains(&"agent_request"),
        "默认关闭时不应发送 agent_request"
    );
    rig_off.cleanup();

    // Case B: 显式开启 -A
    let rig_on = TestRig::start_with_opts(None, false).await;
    let h_on = SshSession::connect_raw_with_options(
        rig_on.db.clone(),
        "127.0.0.1",
        rig_on.port,
        TEST_USER,
        &ClientAuth::Password { password: TEST_PASS.to_string() },
        None,
        true,
    )
    .await
    .unwrap();
    let _s_on = SshSession::open_pty_on_handle_with_agent(h_on, None, true)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let evs = rig_on.events.lock().await;
            if evs.contains(&"agent_request") && evs.contains(&"shell_request") {
                let ia = evs.iter().position(|&e| e == "agent_request").unwrap();
                let is = evs.iter().position(|&e| e == "shell_request").unwrap();
                assert!(ia < is, "agent_request 必须在 shell_request 之前: {evs:?}");
                return;
            }
            drop(evs);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("开启 -A 时服务端应收到 agent_request");
    rig_on.cleanup();
}

/// 最小化 OpenSSH Agent 协议模拟服务端（运行在 tokio::io::duplex 上）：
/// 严格实现 SSH_AGENTC_REQUEST_IDENTITIES (11) 与 SSH_AGENTC_SIGN_REQUEST (13)，
/// 用于端到端验证 Termix 的 list_agent_keys + AgentSigner + try_auth_with_agent 全链路。
fn spawn_mock_agent_server(
    key: russh::keys::PrivateKey,
    comment: &'static str,
) -> tokio::io::DuplexStream {
    let (client_io, mut server_io) = tokio::io::duplex(16 * 1024);
    tokio::spawn(async move {
        let write_str = |buf: &mut Vec<u8>, bytes: &[u8]| {
            buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            buf.extend_from_slice(bytes);
        };
        let read_str = |slice: &[u8], pos: &mut usize| -> Option<Vec<u8>> {
            if *pos + 4 > slice.len() {
                return None;
            }
            let n = u32::from_be_bytes(slice[*pos..*pos + 4].try_into().ok()?) as usize;
            *pos += 4;
            if *pos + n > slice.len() {
                return None;
            }
            let out = slice[*pos..*pos + n].to_vec();
            *pos += n;
            Some(out)
        };
        let pub_blob = {
            use russh::keys::ssh_encoding::Encode;
            let mut b = Vec::new();
            key.public_key().key_data().encode(&mut b).unwrap();
            b
        };
        loop {
            let mut len_buf = [0u8; 4];
            if server_io.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            let frame_len = u32::from_be_bytes(len_buf) as usize;
            let mut frame = vec![0u8; frame_len];
            if server_io.read_exact(&mut frame).await.is_err() {
                break;
            }
            let mut reply = Vec::new();
            match frame.first().copied() {
                Some(11) => {
                    // SSH_AGENT_IDENTITIES_ANSWER (12)
                    reply.push(12);
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    write_str(&mut reply, &pub_blob);
                    write_str(&mut reply, comment.as_bytes());
                }
                Some(13) => {
                    // SSH_AGENTC_SIGN_REQUEST (13) -> SSH_AGENT_SIGN_RESPONSE (14)
                    let mut pos = 1usize;
                    let req_blob = read_str(&frame, &mut pos).unwrap_or_default();
                    let data = read_str(&frame, &mut pos).unwrap_or_default();
                    if req_blob == pub_blob {
                        let sig: russh::keys::ssh_key::Signature =
                            russh::keys::signature::Signer::try_sign(&key, &data).unwrap();
                        use russh::keys::ssh_encoding::Encode;
                        let mut sig_blob = Vec::new();
                        sig.encode(&mut sig_blob).unwrap();
                        reply.push(14);
                        write_str(&mut reply, &sig_blob);
                    } else {
                        reply.push(5); // SSH_AGENT_FAILURE
                    }
                }
                _ => reply.push(5),
            }
            let len_bytes = (reply.len() as u32).to_be_bytes();
            if server_io.write_all(&len_bytes).await.is_err()
                || server_io.write_all(&reply).await.is_err()
                || server_io.flush().await.is_err()
            {
                break;
            }
        }
    });
    client_io
}

#[tokio::test]
async fn test_ssh_agent_auth_real_protocol_and_list_keys() {
    let key = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
        .expect("生成 Agent 测试密钥失败");
    let pubkey = key.public_key().clone();
    let other_key = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
        .unwrap();

    // 1. 验证 list_agent_keys 真实协议解码
    let io_list = spawn_mock_agent_server(key.clone(), "e2e@termix");
    let agent_list = russh::keys::agent::client::AgentClient::connect(io_list);
    let st = list_agent_keys("Mock Agent", agent_list).await;
    assert!(st.available);
    assert_eq!(st.source, "Mock Agent");
    assert_eq!(st.keys.len(), 1);
    assert_eq!(st.keys[0].comment, "e2e@termix");
    assert_eq!(
        st.keys[0].fingerprint,
        pubkey.fingerprint(russh::keys::HashAlg::Sha256).to_string()
    );

    // 2. 启动允许该公钥的真实 russh 服务端，验证 try_auth_with_agent 签名认证通过
    let rig = TestRig::start_with_opts(Some(pubkey), false).await;
    let stream_ok = tokio::net::TcpStream::connect(("127.0.0.1", rig.port))
        .await
        .unwrap();
    let handler_ok = ClientHandler::new(
        rig.db.clone(),
        "127.0.0.1",
        rig.port,
        Arc::new(std::sync::Mutex::new(None)),
    );
    let mut handle_ok = russh::client::connect_stream(
        Arc::new(russh::client::Config::default()),
        stream_ok,
        handler_ok,
    )
    .await
    .unwrap();
    let io_ok = spawn_mock_agent_server(key, "e2e@termix");
    let agent_ok = russh::keys::agent::client::AgentClient::connect(io_ok);
    let (ok, count) = try_auth_with_agent(&mut handle_ok, TEST_USER, "Mock Agent", agent_ok, &None)
        .await
        .expect("Agent 签名认证应无错误");
    assert!(ok, "匹配公钥应认证通过");
    assert_eq!(count, 1);
    assert!(rig.events.lock().await.contains(&"auth_publickey_ok"));
    let _pty = SshSession::open_pty_on_handle(handle_ok, None)
        .await
        .expect("Agent 认证后打开 PTY 应成功");

    // 3. 验证不匹配的公钥被服务器拒绝
    let stream_bad = tokio::net::TcpStream::connect(("127.0.0.1", rig.port))
        .await
        .unwrap();
    let handler_bad = ClientHandler::new(
        rig.db.clone(),
        "127.0.0.1",
        rig.port,
        Arc::new(std::sync::Mutex::new(None)),
    );
    let mut handle_bad = russh::client::connect_stream(
        Arc::new(russh::client::Config::default()),
        stream_bad,
        handler_bad,
    )
    .await
    .unwrap();
    let io_bad = spawn_mock_agent_server(other_key, "wrong@termix");
    let agent_bad = russh::keys::agent::client::AgentClient::connect(io_bad);
    let (ok_bad, count_bad) =
        try_auth_with_agent(&mut handle_bad, TEST_USER, "Mock Agent", agent_bad, &None)
            .await
            .unwrap();
    assert!(!ok_bad, "不匹配公钥应被拒绝");
    assert_eq!(count_bad, 1);

    rig.cleanup();
}
