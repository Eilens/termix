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
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use termix_lib::ssh::{Auth as ClientAuth, SshSession};

const TEST_USER: &str = "tester";
const TEST_PASS: &str = "correct-pass-123";

/* ---------- 测试服务器 ---------- */

#[derive(Clone)]
struct TestServer {
    port: u16,
    forwarded: Option<ChannelId>,
    events: Arc<Mutex<Vec<&'static str>>>,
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
}

impl TestRig {
    async fn start() -> Self {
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

        tokio::spawn(async move {
            let mut sh = TestServer { events: events_for_task, port, forwarded: None };
            let server = sh.run_on_socket(config, &socket);
            let _ = server.await;
        });
        // 等服务器就绪
        tokio::time::sleep(Duration::from_millis(300)).await;

        let db_path = std::env::temp_dir().join(format!(
            "termius-lite-test-{}-{:?}.db",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        let conn = termix_lib::db::init(&db_path).unwrap();
        Self {
            port,
            db_path,
            db: Arc::new(std::sync::Mutex::new(conn)),
            events,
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
                auth_type: "password".into(), secret: None, key_path: None, jump_host_id,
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
        "termius-lite-crud-{}-{:?}.db",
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
        secret: None,
    };
    termix_lib::db::save_host(&conn, &updated).unwrap();
    let got2 = termix_lib::db::get_host(&conn, id).unwrap().unwrap();
    assert_eq!(got2.label, "生产机改名");
    assert_eq!(got2.hostname, "192.0.2.11");
    assert_eq!(got2.key_path.as_deref(), Some("/path/to/key"));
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
