//! 通用堡垒机拉起适配模块（CLI 参数解析 + 凭据脱敏 + 内存清理）。
//!
//! 本模块保持纯函数化、零网络依赖，便于独立测试与跨平台编译。
//! 支持按优先级解析：
//! 1. PuTTY 风格：`tool.exe -ssh -P 22 -l user host`
//! 2. PuTTY 带密码扩展：`tool.exe -ssh user@host -pw secret -P 22`
//! 3. Xshell / URL 风格：`tool.exe -url ssh://user:pass@host:port`
//! 4. 裸 `ssh://` URL：`tool.exe "ssh://user@host:port"`
//! 5. 无参数 / 无法识别：回退到正常 GUI 模式
//!
//! 退出码规范：
//! - `0`: 正常退出
//! - `1`: 参数错误（如缺失 host、端口非法）
//! - `2`: 连接失败

use serde::Serialize;

/// 退出码常量。
pub const EXIT_OK: i32 = 0;
pub const EXIT_ARG_ERROR: i32 = 1;
pub const EXIT_CONNECT_ERROR: i32 = 2;

/// 端口转发参数（解析保留，不报错）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForwardSpec {
    pub kind: char, // 'L' | 'R' | 'D'
    pub spec: String,
}

/// 敏感字符串包装：Drop 时覆盖底层字节，避免凭据残留内存。
#[derive(Clone, PartialEq, Eq)]
pub struct SensitiveString(String);

impl SensitiveString {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for SensitiveString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("\"****\"")
    }
}

impl Drop for SensitiveString {
    fn drop(&mut self) {
        // SAFETY: 通过 volatile 写入清零 String 底层缓冲区，防止被编译器优化掉。
        unsafe {
            let bytes = self.0.as_bytes_mut();
            for b in bytes.iter_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        self.0.clear();
    }
}

/// 解析后的堡垒机连接请求。
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<SensitiveString>,
    pub key_path: Option<String>,
    pub forwards: Vec<ForwardSpec>,
    pub proxy_command: Option<String>,
    /// 堡垒机拉起默认开启仅交互模式（禁止 exec 探测与自动 SFTP/额外通道）。
    pub interactive_only: bool,
    /// 来源格式标记（便于日志定位，不含凭据）。
    pub source_format: String,
    /// 忽略的未知参数或非致命警告。
    pub warnings: Vec<String>,
    /// 脱敏后的原始参数字符串（用于日志与错误排查）。
    pub redacted_args: String,
}

impl LaunchRequest {
    pub fn target_label(&self) -> String {
        format!("{}@{}:{}", self.username, self.host, self.port)
    }

    /// 安全摘要（绝不包含明文密码/票据）。
    pub fn redacted_summary(&self) -> String {
        let auth_desc = if self.key_path.is_some() {
            "key"
        } else if self.password.is_some() {
            "password(****)"
        } else {
            "none"
        };
        let mode = if self.interactive_only {
            "interactive-only"
        } else {
            "normal"
        };
        format!(
            "format={} target={} auth={} mode={} forwards={} proxy_cmd={}",
            self.source_format,
            self.target_label(),
            auth_desc,
            mode,
            self.forwards.len(),
            if self.proxy_command.is_some() { "yes" } else { "no" }
        )
    }
}

/// 返回给前端的安全信息 DTO（严格不包含密码）。
#[derive(Debug, Clone, Serialize)]
pub struct LaunchInfoDto {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    pub interactive_only: bool,
    pub source_format: String,
    pub warnings: Vec<String>,
    pub has_proxy_command: bool,
}

impl From<&LaunchRequest> for LaunchInfoDto {
    fn from(req: &LaunchRequest) -> Self {
        let auth_type = if req.key_path.is_some() {
            "key"
        } else if req.password.is_some() {
            "password"
        } else {
            "none"
        };
        Self {
            label: req.target_label(),
            host: req.host.clone(),
            port: req.port,
            username: req.username.clone(),
            auth_type: auth_type.to_string(),
            interactive_only: req.interactive_only,
            source_format: req.source_format.clone(),
            warnings: req.warnings.clone(),
            has_proxy_command: req.proxy_command.is_some(),
        }
    }
}

/// 参数解析结果。
#[derive(Debug)]
pub enum ParseResult {
    /// 无参数或完全无法识别：回退正常 GUI 模式。
    GuiMode { warnings: Vec<String> },
    /// 识别为堡垒机/SSH 拉起请求。
    Connect(LaunchRequest),
    /// 明确处于 SSH 参数模式但参数非法（例如缺失 host、端口错误）。
    Error {
        code: i32,
        message: String,
        redacted_args: String,
    },
}

/// 从真实进程环境变量解析 `argv`（跳过 `argv[0]`）。
pub fn parse_args(args: &[String]) -> ParseResult {
    parse_args_with_env(args, |k| std::env::var(k).ok())
}

/// 纯函数解析器：通过注入 `env_lookup` 解耦环境变量读取，便于单元测试。
pub fn parse_args_with_env<F>(args: &[String], env_lookup: F) -> ParseResult
where
    F: Fn(&str) -> Option<String>,
{
    if args.is_empty() {
        return ParseResult::GuiMode { warnings: Vec::new() };
    }

    let redacted_args = redact_args(args);

    let mut host: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut username: Option<String> = None;
    let mut password: Option<SensitiveString> = None;
    let mut key_path: Option<String> = None;
    let mut forwards: Vec<ForwardSpec> = Vec::new();
    let mut proxy_command: Option<String> = None;
    let mut interactive_override: Option<bool> = None;
    let mut warnings: Vec<String> = Vec::new();
    let mut saw_ssh_intent = false;
    let mut url_value: Option<String> = None;
    let mut source_format = "putty".to_string();
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let lower = arg.to_ascii_lowercase();

        // 区分大小写的 -L / -R / -D 端口转发（必须放在 lower 匹配之前，避免 -L 与 -l 用户名冲突）
        if arg == "-L" || arg == "-R" || arg == "-D" {
            saw_ssh_intent = true;
            let kind = arg.chars().nth(1).unwrap();
            if let Some(spec) = args.get(i + 1) {
                forwards.push(ForwardSpec {
                    kind,
                    spec: spec.clone(),
                });
                i += 2;
                continue;
            }
            return ParseResult::Error {
                code: EXIT_ARG_ERROR,
                message: format!("参数 {arg} 缺少转发规则（参数: {redacted_args}）"),
                redacted_args,
            };
        }

        match lower.as_str() {
            // 明确交互模式开关
            "--interactive-only" => {
                interactive_override = Some(true);
                i += 1;
                continue;
            }
            "--no-interactive-only" => {
                interactive_override = Some(false);
                i += 1;
                continue;
            }
            // PuTTY / OpenSSH 协议与常见布尔开关（安全忽略或记录意图）
            "-ssh" => {
                saw_ssh_intent = true;
                i += 1;
                continue;
            }
            "-2" | "-batch" | "-t" | "-c" | "-n" | "-v" | "-agent" | "-noagent" | "-x" | "-a"
            | "-4" | "-6" => {
                i += 1;
                continue;
            }
            // Xshell / URL 风格
            "-url" => {
                saw_ssh_intent = true;
                source_format = "xshell-url".to_string();
                if i + 1 < args.len() {
                    url_value = Some(args[i + 1].clone());
                    i += 2;
                    continue;
                }
                return ParseResult::Error {
                    code: EXIT_ARG_ERROR,
                    message: format!("参数 -url 缺少 URL 值（参数: {redacted_args}）"),
                    redacted_args,
                };
            }
            // 端口：-P / -p
            "-P" | "-p" => {
                saw_ssh_intent = true;
                let Some(val) = args.get(i + 1) else {
                    return ParseResult::Error {
                        code: EXIT_ARG_ERROR,
                        message: format!("参数 {arg} 缺少端口号（参数: {redacted_args}）"),
                        redacted_args,
                    };
                };
                match parse_port(val) {
                    Ok(p) => port = Some(p),
                    Err(e) => {
                        return ParseResult::Error {
                            code: EXIT_ARG_ERROR,
                            message: format!("{e}（参数: {redacted_args}）"),
                            redacted_args,
                        };
                    }
                }
                i += 2;
                continue;
            }
            // 用户名：-l
            "-l" => {
                saw_ssh_intent = true;
                let Some(val) = args.get(i + 1) else {
                    return ParseResult::Error {
                        code: EXIT_ARG_ERROR,
                        message: format!("参数 -l 缺少用户名（参数: {redacted_args}）"),
                        redacted_args,
                    };
                };
                username = Some(val.clone());
                i += 2;
                continue;
            }
            // 密码：-pw（注意 PuTTY 区分大小写或部分堡垒机传 -PW）
            "-pw" => {
                saw_ssh_intent = true;
                source_format = "putty-pw".to_string();
                let Some(val) = args.get(i + 1) else {
                    return ParseResult::Error {
                        code: EXIT_ARG_ERROR,
                        message: format!("参数 {arg} 缺少密码值（参数: {redacted_args}）"),
                        redacted_args,
                    };
                };
                if !val.is_empty() {
                    password = Some(SensitiveString::new(val.clone()));
                }
                i += 2;
                continue;
            }
            // 私钥：-i
            "-i" => {
                saw_ssh_intent = true;
                let Some(val) = args.get(i + 1) else {
                    return ParseResult::Error {
                        code: EXIT_ARG_ERROR,
                        message: format!("参数 -i 缺少私钥路径（参数: {redacted_args}）"),
                        redacted_args,
                    };
                };
                key_path = Some(val.clone());
                i += 2;
                continue;
            }
            // ProxyCommand
            "-proxycmd" => {
                saw_ssh_intent = true;
                if let Some(val) = args.get(i + 1) {
                    proxy_command = Some(val.clone());
                    i += 2;
                    continue;
                }
                return ParseResult::Error {
                    code: EXIT_ARG_ERROR,
                    message: format!("参数 -proxycmd 缺少命令内容（参数: {redacted_args}）"),
                    redacted_args,
                };
            }
            "-o" => {
                saw_ssh_intent = true;
                if let Some(opt) = args.get(i + 1) {
                    if let Some(pc) = extract_proxy_command_option(opt) {
                        proxy_command = Some(pc);
                    } else {
                        warnings.push(format!("已忽略未知 SSH 选项: -o {}", redact_log_text(opt)));
                    }
                    i += 2;
                    continue;
                }
                warnings.push("参数 -o 缺少选项值，已忽略".to_string());
                i += 1;
                continue;
            }
            _ => {}
        }

        // 紧贴参数形式：-P22 / -p2222 / -ladmin / -pwsecret
        if (arg.starts_with("-P") || arg.starts_with("-p")) && arg.len() > 2 && arg[2..].chars().all(|c| c.is_ascii_digit()) {
            saw_ssh_intent = true;
            match parse_port(&arg[2..]) {
                Ok(p) => port = Some(p),
                Err(e) => {
                    return ParseResult::Error {
                        code: EXIT_ARG_ERROR,
                        message: format!("{e}（参数: {redacted_args}）"),
                        redacted_args,
                    };
                }
            }
            i += 1;
            continue;
        }
        if arg.starts_with("-l") && arg.len() > 2 && !arg.starts_with("-l=") {
            saw_ssh_intent = true;
            username = Some(arg[2..].to_string());
            i += 1;
            continue;
        }
        if (lower.starts_with("-pw=") || lower.starts_with("-pw")) && arg.len() > 3 {
            saw_ssh_intent = true;
            source_format = "putty-pw".to_string();
            let raw_pw = if arg.as_bytes().get(3) == Some(&b'=') {
                &arg[4..]
            } else {
                &arg[3..]
            };
            if !raw_pw.is_empty() {
                password = Some(SensitiveString::new(raw_pw.to_string()));
            }
            i += 1;
            continue;
        }
        if lower.starts_with("-url=") && arg.len() > 5 {
            saw_ssh_intent = true;
            source_format = "xshell-url".to_string();
            url_value = Some(arg[5..].to_string());
            i += 1;
            continue;
        }
        if (arg.starts_with("-L") || arg.starts_with("-R") || arg.starts_with("-D")) && arg.len() > 2 {
            saw_ssh_intent = true;
            let kind = arg.chars().nth(1).unwrap();
            forwards.push(ForwardSpec {
                kind,
                spec: arg[2..].to_string(),
            });
            i += 1;
            continue;
        }

        // 裸 ssh:// URL
        if lower.starts_with("ssh://") {
            saw_ssh_intent = true;
            if url_value.is_none() {
                url_value = Some(arg.clone());
                source_format = "ssh-url".to_string();
            }
            i += 1;
            continue;
        }

        // 未知选项：记录警告并忽略，不崩溃
        if arg.starts_with('-') {
            warnings.push(format!("已忽略未知参数: {}", redact_log_text(arg)));
            i += 1;
            continue;
        }

        positional.push(arg.clone());
        i += 1;
    }

    // 优先处理 URL（-url 或 裸 ssh://）
    if let Some(raw_url) = url_value {
        match parse_ssh_url(&raw_url) {
            Ok(parsed) => {
                host = Some(parsed.host);
                if port.is_none() {
                    port = parsed.port;
                }
                if username.is_none() {
                    username = parsed.username;
                }
                if password.is_none() {
                    password = parsed.password;
                }
            }
            Err(e) => {
                return ParseResult::Error {
                    code: EXIT_ARG_ERROR,
                    message: format!("URL 解析失败: {e}（参数: {redacted_args}）"),
                    redacted_args,
                };
            }
        }
    }

    // 从位置参数提取主机（兼容 user@host[:port] 与纯 host）
    if host.is_none() {
        if let Some(last) = positional.last() {
            let (u, h, p) = parse_user_host_port(last);
            if !h.is_empty() {
                host = Some(h);
                if username.is_none() {
                    username = u;
                }
                if port.is_none() {
                    port = p;
                }
            }
        }
    }

    // 完全无法识别（无 ssh 意图、无 url、无有效主机）：回退正常 GUI 启动
    if !saw_ssh_intent && host.is_none() {
        return ParseResult::GuiMode { warnings };
    }

    // 有 SSH 意图但缺失主机 → 参数错误，退出码 1
    let Some(final_host) = host.filter(|h| !h.trim().is_empty()) else {
        return ParseResult::Error {
            code: EXIT_ARG_ERROR,
            message: format!("缺失目标主机地址 host（参数: {redacted_args}）"),
            redacted_args,
        };
    };

    // 环境变量兜底读取凭据（不落盘）
    if password.is_none() {
        for var in ["SSH_PASSWORD", "SSH_PASS"] {
            if let Some(val) = env_lookup(var) {
                if !val.is_empty() {
                    password = Some(SensitiveString::new(val));
                    break;
                }
            }
        }
    }

    // 环境变量兜底读取 ProxyCommand
    if proxy_command.is_none() {
        for var in ["SSH_PROXY_COMMAND", "PROXY_COMMAND"] {
            if let Some(val) = env_lookup(var) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    proxy_command = Some(trimmed.to_string());
                    break;
                }
            }
        }
    }

    let final_user = username
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "root".to_string());

    // 堡垒机参数拉起默认开启仅交互模式，支持 --interactive-only / --no-interactive-only 显式覆盖
    let interactive_only = interactive_override.unwrap_or(true);

    ParseResult::Connect(LaunchRequest {
        host: final_host,
        port: port.unwrap_or(22),
        username: final_user,
        password,
        key_path,
        forwards,
        proxy_command,
        interactive_only,
        source_format,
        warnings,
        redacted_args,
    })
}

struct ParsedUrl {
    username: Option<String>,
    password: Option<SensitiveString>,
    host: String,
    port: Option<u16>,
}

/// 解析 `ssh://[user[:pass]@]host[:port][/...]`。
/// 先按最后一个 `@` 分割 userinfo 与 host:port，再分别做百分号解码，
/// 避免密码中编码的 `%40`(`@`)、`%23`(`#`)、`%25`(`%`)、`%3A`(`:`) 干扰边界判断。
fn parse_ssh_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("ssh://") {
        &trimmed[6..]
    } else {
        return Err("URL 必须以 ssh:// 开头".to_string());
    };

    // 去除路径/查询/fragment（注意密码中的 # 应编码为 %23）
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    if authority.is_empty() {
        return Err("URL 缺少主机地址".to_string());
    }

    let (userinfo, hostport) = match authority.rfind('@') {
        Some(idx) => (Some(&authority[..idx]), &authority[idx + 1..]),
        None => (None, authority),
    };

    let (username, password) = if let Some(ui) = userinfo {
        match ui.find(':') {
            Some(colon) => {
                let u = percent_decode(&ui[..colon]);
                let p = percent_decode(&ui[colon + 1..]);
                (
                    if u.is_empty() { None } else { Some(u) },
                    if p.is_empty() {
                        None
                    } else {
                        Some(SensitiveString::new(p))
                    },
                )
            }
            None => {
                let u = percent_decode(ui);
                (if u.is_empty() { None } else { Some(u) }, None)
            }
        }
    } else {
        (None, None)
    };

    let (host, port) = split_host_port(hostport)?;
    if host.is_empty() {
        return Err("URL 缺少主机地址".to_string());
    }

    Ok(ParsedUrl {
        username,
        password,
        host,
        port,
    })
}

/// 解析 `user@host[:port]` 或 `host[:port]`。
fn parse_user_host_port(input: &str) -> (Option<String>, String, Option<u16>) {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return (None, String::new(), None);
    }
    let (user, hostport) = match trimmed.rfind('@') {
        Some(idx) => (Some(trimmed[..idx].to_string()), &trimmed[idx + 1..]),
        None => (None, trimmed),
    };
    let (host, port) = split_host_port(hostport).unwrap_or_else(|_| (hostport.to_string(), None));
    (user.filter(|u| !u.is_empty()), host, port)
}

/// 分割 host 与可选 port（支持 IPv6 `[::1]:22`）。
fn split_host_port(hostport: &str) -> Result<(String, Option<u16>), String> {
    if hostport.starts_with('[') {
        if let Some(end) = hostport.find(']') {
            let host = hostport[1..end].to_string();
            let after = &hostport[end + 1..];
            if after.is_empty() {
                return Ok((host, None));
            }
            if let Some(port_str) = after.strip_prefix(':') {
                let p = parse_port(port_str)?;
                return Ok((host, Some(p)));
            }
            return Err(format!("无效的主机端口格式: {hostport}"));
        }
        return Err(format!("IPv6 地址缺少右括号: {hostport}"));
    }

    if let Some(colon) = hostport.rfind(':') {
        let maybe_port = &hostport[colon + 1..];
        if !maybe_port.is_empty() && maybe_port.chars().all(|c| c.is_ascii_digit()) {
            let host = hostport[..colon].to_string();
            let p = parse_port(maybe_port)?;
            return Ok((host, Some(p)));
        }
    }
    Ok((hostport.to_string(), None))
}

fn parse_port(s: &str) -> Result<u16, String> {
    let p: u16 = s
        .trim()
        .parse()
        .map_err(|_| format!("无效端口号: {s}"))?;
    if p == 0 {
        return Err(format!("端口号不能为 0: {s}"));
    }
    Ok(p)
}

fn extract_proxy_command_option(opt: &str) -> Option<String> {
    let trimmed = opt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("proxycommand") {
        let value = &trimmed[trimmed.len() - rest.len()..];
        let cleaned = value.trim_start_matches(|c: char| c == '=' || c.is_ascii_whitespace());
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// 标准 URL 百分号解码（遇到非法 `%` 序列保留原样，不 panic）。
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 日志脱敏：对 CLI 参数数组中的 `-pw <secret>` 与 URL 内密码替换为 `****`。
pub fn redact_args(args: &[String]) -> String {
    let mut out = Vec::with_capacity(args.len());
    let mut mask_next = false;
    for arg in args {
        if mask_next {
            out.push("****".to_string());
            mask_next = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if lower == "-pw" {
            out.push(arg.clone());
            mask_next = true;
            continue;
        }
        if lower.starts_with("-pw=") && arg.len() > 4 {
            out.push(format!("{}=****", &arg[..3]));
            continue;
        }
        if lower.starts_with("-pw") && arg.len() > 3 {
            out.push(format!("{}****", &arg[..3]));
            continue;
        }
        out.push(redact_log_text(arg));
    }
    out.join(" ")
}

/// 日志脱敏：对任意文本中的 `ssh://user:pass@host`、`password=...`、`token=...`、`access_token=...`、`Bearer ...`、`-pw ...` 等脱敏。
pub fn redact_log_text(text: &str) -> String {
    let mut s = redact_ssh_urls(text);
    for key in [
        "password=",
        "passwd=",
        "token=",
        "access_token=",
        "ticket=",
        "secret=",
        "api_key=",
        "apikey=",
        "auth=",
        "pwd=",
    ] {
        s = redact_kv_pair(&s, key);
    }
    for prefix in ["bearer ", "-pw "] {
        s = redact_space_value(&s, prefix);
    }
    s
}

fn redact_space_value(text: &str, prefix_lower: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.to_ascii_lowercase().find(prefix_lower) {
        let end = pos + prefix_lower.len();
        result.push_str(&rest[..end]);
        let after = &rest[end..];
        let val_end = after
            .find(|c: char| c.is_ascii_whitespace() || c == '&' || c == ';' || c == ',' || c == '"' || c == '\'')
            .unwrap_or(after.len());
        result.push_str("****");
        rest = &after[val_end..];
    }
    result.push_str(rest);
    result
}

fn redact_ssh_urls(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.to_ascii_lowercase().find("ssh://") {
        result.push_str(&rest[..pos + 6]);
        let after_scheme = &rest[pos + 6..];
        let end = after_scheme
            .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '?' || c == '"' || c == '\'')
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..end];
        if let Some(at_pos) = authority.rfind('@') {
            let userinfo = &authority[..at_pos];
            if let Some(colon) = userinfo.find(':') {
                result.push_str(&userinfo[..colon + 1]);
                result.push_str("****");
                result.push_str(&authority[at_pos..]);
            } else {
                result.push_str(authority);
            }
        } else {
            result.push_str(authority);
        }
        rest = &after_scheme[end..];
    }
    result.push_str(rest);
    result
}

fn redact_kv_pair(text: &str, key_lower: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.to_ascii_lowercase().find(key_lower) {
        let key_end = pos + key_lower.len();
        result.push_str(&rest[..key_end]);
        let after = &rest[key_end..];
        let val_end = after
            .find(|c: char| c.is_ascii_whitespace() || c == '&' || c == ';' || c == ',' || c == '"' || c == '\'')
            .unwrap_or(after.len());
        result.push_str("****");
        rest = &after[val_end..];
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svec(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn putty_standard_args() {
        let args = svec(&["-ssh", "-P", "2222", "-l", "admin", "10.0.0.1"]);
        let res = parse_args_with_env(&args, |_| None);
        match res {
            ParseResult::Connect(req) => {
                assert_eq!(req.host, "10.0.0.1");
                assert_eq!(req.port, 2222);
                assert_eq!(req.username, "admin");
                assert!(req.password.is_none());
                assert!(req.interactive_only, "堡垒机拉起默认开启 interactive-only");
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn putty_user_at_host_with_password_and_forward() {
        let args = svec(&[
            "-ssh",
            "admin@10.0.0.2",
            "-pw",
            "s3cr3t!",
            "-P",
            "2200",
            "-L",
            "8080:127.0.0.1:80",
            "-R",
            "9090:127.0.0.1:90",
            "-D",
            "1080",
        ]);
        let res = parse_args_with_env(&args, |_| None);
        match res {
            ParseResult::Connect(req) => {
                assert_eq!(req.host, "10.0.0.2");
                assert_eq!(req.port, 2200);
                assert_eq!(req.username, "admin");
                assert_eq!(req.password.as_ref().unwrap().expose(), "s3cr3t!");
                assert_eq!(req.forwards.len(), 3);
                assert!(!req.redacted_args.contains("s3cr3t!"));
                assert!(req.redacted_args.contains("****"));
                assert!(!req.redacted_summary().contains("s3cr3t!"));
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn xshell_url_with_special_chars_decoded() {
        let args = svec(&["-url", "ssh://admin:p%40ss%23%25%3A1@10.0.0.1:2222"]);
        let res = parse_args_with_env(&args, |_| None);
        match res {
            ParseResult::Connect(req) => {
                assert_eq!(req.host, "10.0.0.1");
                assert_eq!(req.port, 2222);
                assert_eq!(req.username, "admin");
                assert_eq!(req.password.as_ref().unwrap().expose(), "p@ss#%:1");
                assert!(!req.redacted_args.contains("p%40ss"));
                assert!(req.redacted_args.contains("ssh://admin:****@10.0.0.1:2222"));
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn bare_ssh_url_and_ipv6() {
        let args = svec(&["ssh://ops@[::1]:2222"]);
        let res = parse_args_with_env(&args, |_| None);
        match res {
            ParseResult::Connect(req) => {
                assert_eq!(req.host, "::1");
                assert_eq!(req.port, 2222);
                assert_eq!(req.username, "ops");
                assert!(req.interactive_only);
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn missing_host_returns_exit_code_1() {
        let args = svec(&["-ssh", "-P", "2222", "-l", "admin"]);
        let res = parse_args_with_env(&args, |_| None);
        match res {
            ParseResult::Error { code, message, .. } => {
                assert_eq!(code, EXIT_ARG_ERROR);
                assert!(message.contains("host"));
            }
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn unknown_flag_ignored_and_gui_fallback() {
        // 无参数 -> GUI 模式
        match parse_args_with_env(&[], |_| None) {
            ParseResult::GuiMode { .. } => {}
            other => panic!("expected GuiMode, got {other:?}"),
        }

        // 完全无法识别 -> 回退 GUI 模式，不崩溃
        let unknown = svec(&["--some-random-flag"]);
        match parse_args_with_env(&unknown, |_| None) {
            ParseResult::GuiMode { warnings } => {
                assert!(!warnings.is_empty());
            }
            other => panic!("expected GuiMode, got {other:?}"),
        }

        // SSH 模式下带未知参数 -> 忽略并记录警告
        let mixed = svec(&["-ssh", "--unknown", "-P", "22", "-l", "root", "192.168.1.5"]);
        match parse_args_with_env(&mixed, |_| None) {
            ParseResult::Connect(req) => {
                assert_eq!(req.host, "192.168.1.5");
                assert_eq!(req.warnings.len(), 1);
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn invalid_port_returns_error() {
        let args = svec(&["-ssh", "-P", "notaport", "10.0.0.1"]);
        match parse_args_with_env(&args, |_| None) {
            ParseResult::Error { code, .. } => assert_eq!(code, EXIT_ARG_ERROR),
            other => panic!("expected Error, got {other:?}"),
        }
    }

    #[test]
    fn interactive_only_override_and_env_password() {
        let args = svec(&["-ssh", "--no-interactive-only", "-l", "dev", "10.0.0.9"]);
        let res = parse_args_with_env(&args, |k| {
            if k == "SSH_PASS" {
                Some("env_ticket_123".to_string())
            } else {
                None
            }
        });
        match res {
            ParseResult::Connect(req) => {
                assert!(!req.interactive_only);
                assert_eq!(req.password.as_ref().unwrap().expose(), "env_ticket_123");
            }
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn proxy_command_and_log_redaction() {
        let args = svec(&[
            "-ssh",
            "-o",
            "ProxyCommand=ssh -W %h:%p jump@bastion",
            "target.internal",
        ]);
        match parse_args_with_env(&args, |_| None) {
            ParseResult::Connect(req) => {
                assert_eq!(req.proxy_command.as_deref(), Some("ssh -W %h:%p jump@bastion"));
            }
            other => panic!("expected Connect, got {other:?}"),
        }

        let redacted = redact_log_text("connect ssh://u:my%40pw@10.0.0.1:22 token=abcdef ticket=xyz");
        assert!(!redacted.contains("my%40pw"));
        assert!(!redacted.contains("abcdef"));
        assert!(!redacted.contains("xyz"));
        assert!(redacted.contains("ssh://u:****@10.0.0.1:22"));
        let extra = redact_log_text("termix -pw myPass! access_token=tok123 Bearer eyJhbGciOi");
        assert!(!extra.contains("myPass!"));
        assert!(!extra.contains("tok123"));
        assert!(!extra.contains("eyJhbGciOi"));
        assert!(redacted.contains("token=****"));
        assert!(redacted.contains("ticket=****"));
    }
}
