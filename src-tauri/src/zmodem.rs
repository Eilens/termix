//! Minimal pure-Rust ZMODEM (`rz` / `sz`) implementation for `lrzsz` support.
//! Zero external dependencies; supports both CRC-16 (`ZBIN`) and CRC-32 (`ZBIN32`).

use std::path::PathBuf;

pub const ZPAD: u8 = b'*';
pub const ZDLE: u8 = 0x18; // CAN
pub const XON: u8 = 0x11;

pub const ZBIN: u8 = b'A';
pub const ZHEX: u8 = b'B';
pub const ZBIN32: u8 = b'C';

pub const ZRQINIT: u8 = 0;
pub const ZRINIT: u8 = 1;
pub const ZSINIT: u8 = 2;
pub const ZACK: u8 = 3;
pub const ZFILE: u8 = 4;
pub const ZSKIP: u8 = 5;
pub const ZNAK: u8 = 6;
pub const ZABORT: u8 = 7;
pub const ZFIN: u8 = 8;
pub const ZRPOS: u8 = 9;
pub const ZDATA: u8 = 10;
pub const ZEOF: u8 = 11;
pub const ZCAN: u8 = 16;

pub const ZCRCE: u8 = b'h';
pub const ZCRCG: u8 = b'i';
pub const ZCRCQ: u8 = b'j';
pub const ZCRCW: u8 = b'k';
pub const ZRUB0: u8 = b'l';
pub const ZRUB1: u8 = b'm';

pub const CANOVIO: u8 = 0x02;
pub const CANFC32: u8 = 0x20;

/// Abort sequence accepted by `lrzsz` to cancel immediately.
pub fn abort_seq() -> Vec<u8> {
    let mut v = vec![ZDLE; 8];
    v.extend(vec![0x08u8; 10]);
    v
}

pub fn crc16_update(mut crc: u16, byte: u8) -> u16 {
    crc ^= (byte as u16) << 8;
    for _ in 0..8 {
        if crc & 0x8000 != 0 {
            crc = (crc << 1) ^ 0x1021;
        } else {
            crc <<= 1;
        }
    }
    crc
}

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc = crc16_update(crc, b);
    }
    crc
}

pub fn crc32_finish(data: &[u8], trailer: u8) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data.iter().chain(std::iter::once(&trailer)) {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn crc16_finish(data: &[u8], trailer: u8) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc = crc16_update(crc, b);
    }
    crc16_update(crc, trailer)
}

pub fn encode_hex_header(frame_type: u8, flags: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(24);
    buf.push(ZPAD);
    buf.push(ZPAD);
    buf.push(ZDLE);
    buf.push(ZHEX);
    let mut payload = [0u8; 5];
    payload[0] = frame_type;
    payload[1..5].copy_from_slice(&flags);
    let c = crc16_finish_header(&payload);
    for &b in &payload {
        push_hex(&mut buf, b);
    }
    push_hex(&mut buf, (c >> 8) as u8);
    push_hex(&mut buf, (c & 0xff) as u8);
    buf.push(b'\r');
    buf.push(b'\n');
    if frame_type != ZFIN && frame_type != ZACK {
        buf.push(XON);
    }
    buf
}

/// 计算 5 字节 ZMODEM 帧头的 CRC-32（与 `crc32_finish` 同多项式）。
pub fn crc32_header(payload: &[u8; 5]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in payload {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn crc16_finish_header(payload: &[u8; 5]) -> u16 {
    let mut crc = 0u16;
    for &b in payload {
        crc = crc16_update(crc, b);
    }
    crc
}

fn push_hex(out: &mut Vec<u8>, b: u8) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(HEX[(b >> 4) as usize]);
    out.push(HEX[(b & 0x0f) as usize]);
}

pub fn zdle_escape(out: &mut Vec<u8>, b: u8) {
    match b {
        ZDLE | 0x10 | 0x90 | 0x11 | 0x91 | 0x13 | 0x93 => {
            out.push(ZDLE);
            out.push(b ^ 0x40);
        }
        0x7f => {
            out.push(ZDLE);
            out.push(ZRUB0);
        }
        0xff => {
            out.push(ZDLE);
            out.push(ZRUB1);
        }
        _ => out.push(b),
    }
}

pub fn encode_bin_header(frame_type: u8, flags: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(20);
    buf.push(ZPAD);
    buf.push(ZDLE);
    buf.push(ZBIN);
    let payload = [frame_type, flags[0], flags[1], flags[2], flags[3]];
    let c = crc16_finish_header(&payload);
    for &b in &payload {
        zdle_escape(&mut buf, b);
    }
    zdle_escape(&mut buf, (c >> 8) as u8);
    zdle_escape(&mut buf, (c & 0xff) as u8);
    buf
}

pub fn encode_bin_subpacket(data: &[u8], frameend: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity(data.len() + 16);
    for &b in data {
        zdle_escape(&mut buf, b);
    }
    buf.push(ZDLE);
    buf.push(frameend);
    let c = crc16_finish(data, frameend);
    zdle_escape(&mut buf, (c >> 8) as u8);
    zdle_escape(&mut buf, (c & 0xff) as u8);
    buf
}

pub fn u32_to_flags(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

pub fn flags_to_u32(f: [u8; 4]) -> u32 {
    u32::from_le_bytes(f)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detected {
    Download, // server sent ZRQINIT (sz)
    Upload,   // server sent ZRINIT (rz)
}

/// Scans raw PTY bytes to detect the start of `sz` or `rz`.
#[derive(Default)]
pub struct Detector {
    tail: Vec<u8>,
}

impl Detector {
    /// Returns `Some((mode, bytes_consumed_up_to_header_end))` if detected.
    pub fn feed(&mut self, chunk: &[u8]) -> Option<Detected> {
        self.tail.extend_from_slice(chunk);
        if self.tail.len() > 256 {
            let drop_n = self.tail.len() - 256;
            self.tail.drain(0..drop_n);
        }
        // Look for ZPAD ZDLE 'B' followed by "00" (ZRQINIT) or "01" (ZRINIT)
        for i in 0..self.tail.len().saturating_sub(4) {
            if self.tail[i] == ZPAD && self.tail[i + 1] == ZDLE && self.tail[i + 2] == ZHEX {
                let t0 = self.tail[i + 3];
                let t1 = self.tail[i + 4];
                if t0 == b'0' && t1 == b'0' {
                    self.tail.clear();
                    return Some(Detected::Download);
                }
                if t0 == b'0' && t1 == b'1' {
                    self.tail.clear();
                    return Some(Detected::Upload);
                }
            }
        }
        None
    }

    pub fn reset(&mut self) {
        self.tail.clear();
    }
}

/// Byte reader backed by an async closure / buffer fed from `channel.wait()`.
pub struct ByteReader {
    buf: Vec<u8>,
    pos: usize,
}

impl Default for ByteReader {
    fn default() -> Self {
        Self::new()
    }
}

impl ByteReader {
    pub fn new() -> Self {
        Self { buf: Vec::new(), pos: 0 }
    }

    pub fn push(&mut self, data: &[u8]) {
        if self.pos > 0 && self.pos >= self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        self.buf.extend_from_slice(data);
    }

    pub fn pop(&mut self) -> Option<u8> {
        if self.pos < self.buf.len() {
            let b = self.buf[self.pos];
            self.pos += 1;
            Some(b)
        } else {
            None
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }
}

#[derive(Debug, Clone)]
pub struct Header {
    pub frame_type: u8,
    pub flags: [u8; 4],
    pub is_crc32: bool,
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn recv_channel_bytes(
    channel: &mut russh::Channel<russh::client::Msg>,
) -> Result<Vec<u8>, String> {
    loop {
        match channel.wait().await {
            Some(russh::ChannelMsg::Data { data }) => return Ok(data.to_vec()),
            Some(russh::ChannelMsg::Eof) | Some(russh::ChannelMsg::Close) | None => {
                return Err("SSH 通道已关闭".to_string());
            }
            _ => continue,
        }
    }
}

/// Reads a single byte from `reader`, refilling from `channel` as needed.
pub async fn read_byte(
    reader: &mut ByteReader,
    channel: &mut russh::Channel<russh::client::Msg>,
) -> Result<u8, String> {
    loop {
        if let Some(b) = reader.pop() {
            return Ok(b);
        }
        let chunk = recv_channel_bytes(channel).await?;
        if chunk.is_empty() {
            return Err("ZMODEM 通道已关闭".to_string());
        }
        reader.push(&chunk);
    }
}

/// Reads a ZDLE-decoded byte.
/// Returns `Ok(Ok(byte))` for a normal byte, or `Ok(Err(frameend))` for ZCRCE/G/Q/W.
pub async fn read_zdl(
    reader: &mut ByteReader,
    channel: &mut russh::Channel<russh::client::Msg>,
) -> Result<Result<u8, u8>, String> {
    let b = read_byte(reader, channel).await?;
    if b != ZDLE {
        return Ok(Ok(b));
    }
    let mut can_count = 1;
    loop {
        let c = read_byte(reader, channel).await?;
        match c {
            ZDLE => {
                can_count += 1;
                if can_count >= 5 {
                    return Err("对方已取消传输".to_string());
                }
            }
            ZCRCE | ZCRCG | ZCRCQ | ZCRCW => return Ok(Err(c)),
            ZRUB0 => return Ok(Ok(0x7f)),
            ZRUB1 => return Ok(Ok(0xff)),
            0x11 | 0x91 | 0x13 | 0x93 => continue, // XON/XOFF ignored after ZDLE
            _ if c & 0x60 == 0x40 => return Ok(Ok(c ^ 0x40)),
            _ => return Ok(Ok(c)),
        }
    }
}

/// Reads the next ZMODEM header (ZHEX / ZBIN / ZBIN32).
pub async fn read_header(
    reader: &mut ByteReader,
    channel: &mut russh::Channel<russh::client::Msg>,
) -> Result<Header, String> {
    let mut can_count = 0usize;
    loop {
        let b = read_byte(reader, channel).await?;
        if b == ZPAD {
            let mut n = read_byte(reader, channel).await?;
            while n == ZPAD {
                n = read_byte(reader, channel).await?;
            }
            if n != ZDLE {
                continue;
            }
            let fmt = read_byte(reader, channel).await?;
            match fmt {
                ZHEX => {
                    let mut bytes = [0u8; 7];
                    for slot in &mut bytes {
                        let hi = read_byte(reader, channel).await?;
                        let lo = read_byte(reader, channel).await?;
                        let hv = hex_val(hi).ok_or_else(|| "非法 HEX 帧头".to_string())?;
                        let lv = hex_val(lo).ok_or_else(|| "非法 HEX 帧头".to_string())?;
                        *slot = (hv << 4) | lv;
                    }
                    let payload = [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]];
                    let got = u16::from_be_bytes([bytes[5], bytes[6]]);
                    let expect = crc16_finish_header(&payload);
                    if got != expect {
                        return Err(format!("ZHEX 帧头 CRC16 校验失败 (got {got:#x}, expect {expect:#x})"));
                    }
                    return Ok(Header {
                        frame_type: bytes[0],
                        flags: [bytes[1], bytes[2], bytes[3], bytes[4]],
                        is_crc32: false,
                    });
                }
                ZBIN => {
                    let mut bytes = [0u8; 7];
                    for slot in &mut bytes {
                        match read_zdl(reader, channel).await? {
                            Ok(v) => *slot = v,
                            Err(_) => return Err("意外的 ZBIN 帧结束符".to_string()),
                        }
                    }
                    let payload = [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]];
                    let got = u16::from_be_bytes([bytes[5], bytes[6]]);
                    let expect = crc16_finish_header(&payload);
                    if got != expect {
                        return Err(format!("ZBIN 帧头 CRC16 校验失败 (got {got:#x}, expect {expect:#x})"));
                    }
                    return Ok(Header {
                        frame_type: bytes[0],
                        flags: [bytes[1], bytes[2], bytes[3], bytes[4]],
                        is_crc32: false,
                    });
                }
                ZBIN32 => {
                    let mut bytes = [0u8; 9];
                    for slot in &mut bytes {
                        match read_zdl(reader, channel).await? {
                            Ok(v) => *slot = v,
                            Err(_) => return Err("意外的 ZBIN32 帧结束符".to_string()),
                        }
                    }
                    let payload = [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4]];
                    let got = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]);
                    let expect = crc32_header(&payload);
                    if got != expect {
                        return Err(format!("ZBIN32 帧头 CRC32 校验失败 (got {got:#x}, expect {expect:#x})"));
                    }
                    return Ok(Header {
                        frame_type: bytes[0],
                        flags: [bytes[1], bytes[2], bytes[3], bytes[4]],
                        is_crc32: true,
                    });
                }
                _ => continue,
            }
        } else if b == ZDLE {
            can_count += 1;
            if can_count >= 5 {
                return Err("对方已取消传输".to_string());
            }
        } else {
            can_count = 0;
        }
    }
}

/// 单个 ZMODEM 数据子包最大字节数（16 MiB），防止异常远端发不结束帧打爆内存。
const MAX_SUBPACKET_LEN: usize = 16 * 1024 * 1024;

/// Reads a single data subpacket, verifying CRC-16 or CRC-32.
/// Returns `(data, frameend)`.
pub async fn read_subpacket(
    reader: &mut ByteReader,
    channel: &mut russh::Channel<russh::client::Msg>,
    is_crc32: bool,
) -> Result<(Vec<u8>, u8), String> {
    let mut data = Vec::with_capacity(1024);
    let frameend = loop {
        match read_zdl(reader, channel).await? {
            Ok(b) => {
                if data.len() >= MAX_SUBPACKET_LEN {
                    return Err("ZMODEM 数据子包超过 16 MiB 安全上限".to_string());
                }
                data.push(b);
            }
            Err(end) => break end,
        }
    };
    if is_crc32 {
        let mut crc_bytes = [0u8; 4];
        for slot in &mut crc_bytes {
            if let Ok(b) = read_zdl(reader, channel).await? {
                *slot = b;
            }
        }
        let got = u32::from_le_bytes(crc_bytes);
        let expect = crc32_finish(&data, frameend);
        if got != expect {
            return Err(format!("CRC32 校验失败 (got {got:#x}, expect {expect:#x})"));
        }
    } else {
        let mut crc_bytes = [0u8; 2];
        for slot in &mut crc_bytes {
            if let Ok(b) = read_zdl(reader, channel).await? {
                *slot = b;
            }
        }
        let got = u16::from_be_bytes(crc_bytes);
        let expect = crc16_finish(&data, frameend);
        if got != expect {
            return Err(format!("CRC16 校验失败 (got {got:#x}, expect {expect:#x})"));
        }
    }
    Ok((data, frameend))
}

/// 从 XDG `user-dirs.dirs` 内容中解析 `XDG_DOWNLOAD_DIR` 并展开 `$HOME`。
fn parse_xdg_download_dir(content: &str, home: &str) -> Option<PathBuf> {
    for line in content.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            if val.is_empty() {
                continue;
            }
            let expanded = if val == "$HOME" {
                home.to_string()
            } else if let Some(sub) = val.strip_prefix("$HOME/") {
                format!("{}/{}", home.trim_end_matches('/'), sub)
            } else {
                val.to_string()
            };
            return Some(PathBuf::from(expanded));
        }
    }
    None
}

/// Resolves the Downloads directory across Windows / macOS / Linux (falls back to home, then current dir).
pub fn downloads_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(&profile).join("Downloads");
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        // Linux: 优先尊重 XDG_DOWNLOAD_DIR（兼容中文桌面如 ~/下载）
        if let Ok(xdg_dl) = std::env::var("XDG_DOWNLOAD_DIR") {
            let p = PathBuf::from(xdg_dl.trim());
            if p.is_dir() {
                return p;
            }
        }
        let user_dirs = PathBuf::from(&home).join(".config").join("user-dirs.dirs");
        if let Ok(content) = std::fs::read_to_string(&user_dirs) {
            if let Some(p) = parse_xdg_download_dir(&content, &home) {
                if p.is_dir() {
                    return p;
                }
            }
        }
        let p = PathBuf::from(&home).join("Downloads");
        if p.is_dir() {
            return p;
        }
        let hp = PathBuf::from(&home);
        if hp.is_dir() {
            return hp;
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile);
        if p.is_dir() {
            return p;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

/// Sanitizes filename across Windows/macOS/Linux and avoids overwriting existing files.
pub fn unique_download_path(dir: &PathBuf, raw_name: &str) -> PathBuf {
    let mut clean: String = raw_name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    clean = clean.trim_end_matches(|c| c == '.' || c == ' ').to_string();
    if clean.is_empty() || clean == "." || clean == ".." {
        clean = "download.bin".to_string();
    } else if is_windows_reserved_name(&clean) {
        clean = format!("_{clean}");
    }
    let candidate = dir.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    let path = PathBuf::from(&clean);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&clean);
    let ext = path.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    for i in 1..1000 {
        let p = dir.join(format!("{stem} ({i}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}_{}{ext}", crate::db::now_ts()))
}

/// Parses `filename\0size mtime mode ...` from a `ZFILE` subpacket.
pub fn parse_zfile_info(data: &[u8]) -> (String, u64) {
    let nul = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let name = String::from_utf8_lossy(&data[..nul]).to_string();
    let size = if nul + 1 < data.len() {
        let rest = String::from_utf8_lossy(&data[nul + 1..]);
        rest.split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        0
    };
    (name, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_known_value() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn hex_header_matches_real_lrzsz_zrinit() {
        let hdr = encode_hex_header(ZRINIT, [0, 0, 0, 0x23]);
        let s = String::from_utf8_lossy(&hdr);
        assert!(s.contains("B0100000023be50"), "got: {s:?}");
    }

    #[test]
    fn detector_matches_sz_and_rz() {
        let mut d = Detector::default();
        assert_eq!(d.feed(b"rz waiting to receive.**\x18B0100000023be50\r"), Some(Detected::Upload));
        assert_eq!(d.feed(b"**\x18B00000000000000\r\n"), Some(Detected::Download));
    }

    #[test]
    fn zfile_info_parses_name_and_size() {
        let (n, s) = parse_zfile_info(b"test.txt\01234 1700000000 100644 0\0");
        assert_eq!(n, "test.txt");
        assert_eq!(s, 1234);
    }

    #[test]
    fn parses_xdg_download_dir_with_home_expansion() {
        let sample = "# comment\nXDG_DESKTOP_DIR=\"$HOME/桌面\"\nXDG_DOWNLOAD_DIR=\"$HOME/下载\"\n";
        assert_eq!(
            parse_xdg_download_dir(sample, "/home/alice"),
            Some(PathBuf::from("/home/alice/下载"))
        );
        assert_eq!(
            parse_xdg_download_dir("XDG_DOWNLOAD_DIR=\"/mnt/dl\"\n", "/home/alice"),
            Some(PathBuf::from("/mnt/dl"))
        );
        assert_eq!(parse_xdg_download_dir("XDG_DESKTOP_DIR=\"$HOME/Desktop\"", "/home/alice"), None);
    }

    #[test]
    fn sanitizes_traversal_and_reserved_names() {
        let dir = PathBuf::from("/tmp");
        assert_eq!(unique_download_path(&dir, ".."), dir.join("download.bin"));
        assert_eq!(unique_download_path(&dir, "."), dir.join("download.bin"));
        assert_eq!(unique_download_path(&dir, "CON.txt"), dir.join("_CON.txt"));
        assert_eq!(unique_download_path(&dir, "nul"), dir.join("_nul"));
        assert_eq!(unique_download_path(&dir, "a/../../b.txt"), dir.join("a_.._.._b.txt"));
        assert_eq!(unique_download_path(&dir, "report.pdf. "), dir.join("report.pdf"));
    }
}
