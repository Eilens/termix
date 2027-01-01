//! 终端输出按日期自动轮转保存 + 全局总容量上限（默认 500 MB）。
//!
//! - 日志目录：`<app_data_dir>/logs/`（与 `hosts.db` 同级，不污染下载目录）。
//! - 文件命名：`YYYY-MM-DD_<sanitized_host>_<session_id>.log`（跨天自动切新文件）。
//! - 写入前自动剥离 ANSI 控制序列并规范化换行，生成可直接检索的纯文本日志。
//! - 超过总容量上限（默认 500 MB，范围 10 MB – 10240 MB）时按日期/修改时间从最旧开始清理。

use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const SETTING_AUTO_LOG_ENABLED: &str = "autoLogEnabled";
pub const SETTING_AUTO_LOG_MAX_MB: &str = "autoLogMaxMb";
pub const DEFAULT_AUTO_LOG_ENABLED: bool = true;
pub const DEFAULT_AUTO_LOG_MAX_MB: u64 = 500;
pub const MIN_AUTO_LOG_MAX_MB: u64 = 10;
pub const MAX_AUTO_LOG_MAX_MB: u64 = 10_240;
const PRUNE_INTERVAL_BYTES: u64 = 256 * 1024;
const BYTES_PER_MB: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct TermLogStatus {
    pub dir: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub enabled: bool,
    pub max_mb: u64,
}

#[derive(Debug)]
struct Inner {
    dir: PathBuf,
    enabled: bool,
    max_mb: u64,
    bytes_since_prune: u64,
    last_date: String,
}

#[derive(Clone)]
pub struct TermLogStore(Arc<Mutex<Inner>>);

impl TermLogStore {
    pub fn new(dir: PathBuf, enabled: bool, max_mb: u64) -> Self {
        let clamped = clamp_max_mb(max_mb);
        let _ = fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        if enabled {
            let _ = prune_log_dir(&dir, clamped.saturating_mul(BYTES_PER_MB));
        }
        Self(Arc::new(Mutex::new(Inner {
            dir,
            enabled,
            max_mb: clamped,
            bytes_since_prune: 0,
            last_date: String::new(),
        })))
    }

    pub fn dir(&self) -> PathBuf {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dir
            .clone()
    }

    pub fn status(&self) -> TermLogStatus {
        let (dir, enabled, max_mb) = {
            let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            (g.dir.clone(), g.enabled, g.max_mb)
        };
        let (file_count, total_bytes) = log_dir_usage(&dir);
        TermLogStatus {
            dir: dir.to_string_lossy().to_string(),
            file_count,
            total_bytes,
            enabled,
            max_mb,
        }
    }

    /// 更新运行期开关与总容量上限，并立即按新上限裁剪历史日志。
    pub fn update_config(&self, enabled: bool, max_mb: u64) -> Result<TermLogStatus, String> {
        let validated = validate_max_mb(max_mb)?;
        let dir = {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            g.enabled = enabled;
            g.max_mb = validated;
            g.bytes_since_prune = 0;
            g.dir.clone()
        };
        fs::create_dir_all(&dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
        let _ = prune_log_dir(&dir, validated.saturating_mul(BYTES_PER_MB));
        Ok(self.status())
    }

    /// 清空日志目录下的所有 `.log` 文件（不影响其他文件）。
    pub fn clear_all(&self) -> Result<usize, String> {
        let dir = self.dir();
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(0);
        };
        let mut removed = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            if is_managed_log_file(&path) && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 将一段终端原始字节流（剥离 ANSI 后）追加到当日日志文件，并维持全局容量上限。
    pub fn append_chunk(&self, session_id: &str, target_label: &str, raw: &[u8]) {
        let ts = crate::db::now_ts();
        let date = format_date_ymd(ts);
        self.append_chunk_with_date(session_id, target_label, raw, &date);
    }

    pub fn append_chunk_with_date(
        &self,
        session_id: &str,
        target_label: &str,
        raw: &[u8],
        date_ymd: &str,
    ) {
        let cleaned = strip_ansi(raw);
        if cleaned.is_empty() {
            return;
        }
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled {
            return;
        }
        let max_bytes = g.max_mb.saturating_mul(BYTES_PER_MB);
        if max_bytes == 0 {
            return;
        }
        if fs::create_dir_all(&g.dir).is_err() {
            return;
        }
        let safe_date = if is_valid_ymd(date_ymd) {
            date_ymd
        } else {
            "unknown-date"
        };
        let safe_label = sanitize_log_label(target_label);
        let safe_sid = sanitize_log_label(session_id);
        let filename = format!("{safe_date}_{safe_label}_{safe_sid}.log");
        let path = g.dir.join(filename);

        let slice_to_write = trim_tail_utf8(&cleaned, max_bytes as usize);
        let incoming = slice_to_write.len() as u64;

        let date_changed = g.last_date != safe_date;
        if date_changed || g.bytes_since_prune >= PRUNE_INTERVAL_BYTES || incoming >= max_bytes {
            let budget = max_bytes.saturating_sub(incoming);
            let _ = prune_log_dir(&g.dir, budget);
            g.last_date = safe_date.to_string();
            g.bytes_since_prune = 0;
        }

        // 若单文件本身加上本次写入仍会超出上限，截断重开避免突破总上限
        let cur_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let truncate = cur_len.saturating_add(incoming) > max_bytes;
        let open_res = if truncate {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&path)
        } else {
            OpenOptions::new().create(true).append(true).open(&path)
        };
        if let Ok(mut f) = open_res {
            if f.write_all(slice_to_write.as_bytes()).is_ok() {
                g.bytes_since_prune = g.bytes_since_prune.saturating_add(incoming);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
                }
            }
        }
    }
}

pub fn clamp_max_mb(mb: u64) -> u64 {
    mb.clamp(MIN_AUTO_LOG_MAX_MB, MAX_AUTO_LOG_MAX_MB)
}

pub fn validate_max_mb(mb: u64) -> Result<u64, String> {
    if !(MIN_AUTO_LOG_MAX_MB..=MAX_AUTO_LOG_MAX_MB).contains(&mb) {
        return Err(format!(
            "日志总容量上限必须在 {MIN_AUTO_LOG_MAX_MB} MB 到 {MAX_AUTO_LOG_MAX_MB} MB 之间"
        ));
    }
    Ok(mb)
}

pub fn parse_max_mb_setting(raw: Option<&str>) -> u64 {
    raw.and_then(|s| s.trim().parse::<u64>().ok())
        .map(clamp_max_mb)
        .unwrap_or(DEFAULT_AUTO_LOG_MAX_MB)
}

pub fn parse_enabled_setting(raw: Option<&str>) -> bool {
    match raw.map(str::trim) {
        Some("false") | Some("0") => false,
        Some("true") | Some("1") => true,
        _ => DEFAULT_AUTO_LOG_ENABLED,
    }
}

fn is_valid_ymd(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_managed_log_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("log"))
            .unwrap_or(false)
}

/// 统计日志目录下受管 `.log` 文件数量与总字节数。
pub fn log_dir_usage(dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if is_managed_log_file(&path) {
            if let Ok(meta) = fs::symlink_metadata(&path) {
                count += 1;
                total = total.saturating_add(meta.len());
            }
        }
    }
    (count, total)
}

/// 按日期/修改时间从最旧到最新删除 `.log` 文件，直到总大小 <= `max_bytes`。
pub fn prune_log_dir(dir: &Path, max_bytes: u64) -> Result<(usize, u64), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok((0, 0));
    };
    let mut files: Vec<(String, std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_managed_log_file(&path) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        total = total.saturating_add(len);
        files.push((name, mtime, len, path));
    }
    if total <= max_bytes {
        return Ok((0, total));
    }
    // 优先按文件名前缀日期排序（旧日期先删），同日按 mtime 与文件名排序
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut deleted = 0usize;
    for (_name, _mtime, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            deleted += 1;
        }
    }
    Ok((deleted, total))
}

/// 净化日志文件名片段，避免路径分隔符或特殊字符。
pub fn sanitize_log_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(48));
    for ch in raw.chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Howard Hinnant 公历转换算法：Unix 天数 → `(year, month, day)`。
pub fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}

pub fn format_date_ymd(ts_secs: i64) -> String {
    let days = ts_secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 剥离 ANSI 转义序列（CSI / OSC / 单字符控制）并规范化 `\r\n` → `\n`。
pub fn strip_ansi(input: &[u8]) -> String {
    let text = String::from_utf8_lossy(input);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                // CSI: ESC [ ... final_byte (@..=~)
                Some('[') => {
                    chars.next();
                    for nc in chars.by_ref() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                // OSC: ESC ] ... (BEL or ESC \)
                Some(']') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' {
                            break;
                        }
                        if nc == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // Character set / two-byte escape
                Some('(') | Some(')') | Some('#') => {
                    chars.next();
                    chars.next();
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                continue;
            }
            out.push('\n');
            continue;
        }
        if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn trim_tail_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termix-termlog-{tag}-{}-{}",
            std::process::id(),
            crate::db::now_ts()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn civil_from_days_matches_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(format_date_ymd(0), "1970-01-01");
        // 2024-02-29 leap day: 19782 days since epoch
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        // 2027-01-01 00:00:00 UTC = 1798761600
        assert_eq!(format_date_ymd(1_798_761_600), "2027-01-01");
        assert_eq!(civil_from_days(47_481), (2099, 12, 31));
    }

    #[test]
    fn strip_ansi_cleans_csi_osc_and_preserves_utf8() {
        let raw = "\x1b]0;title\x07\x1b[32m你好\x1b[0m \x1b]7;file://h/tmp\x1b\\world\r\nline2\x08!";
        assert_eq!(strip_ansi(raw.as_bytes()), "你好 world\nline2!");
    }

    #[test]
    fn sanitize_log_label_blocks_traversal() {
        assert_eq!(sanitize_log_label("../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_log_label("root@10.0.0.1:22"), "root_10.0.0.1_22");
        assert_eq!(sanitize_log_label("///"), "session");
    }

    #[test]
    fn append_rotates_by_date_and_enforces_quota_oldest_first() {
        let dir = temp_dir("rotate");
        let store = TermLogStore::new(dir.clone(), true, DEFAULT_AUTO_LOG_MAX_MB);
        // 保留一个非 .log 文件，验证不会被清理逻辑误删
        let keep = dir.join("README.txt");
        fs::write(&keep, b"keep-me").unwrap();

        store.append_chunk_with_date("s1", "web@10.0.0.1:22", b"day1-output\n", "2027-01-01");
        store.append_chunk_with_date("s1", "web@10.0.0.1:22", b"day2-output\n", "2027-01-02");
        store.append_chunk_with_date("s1", "web@10.0.0.1:22", b"day3-output\n", "2027-01-03");

        let (count, total) = log_dir_usage(&dir);
        assert_eq!(count, 3);
        assert!(total > 0);

        // 限制只保留约 2 个最新文件大小（旧日期 2027-01-01 必须先被删掉）
        let (deleted, remaining) = prune_log_dir(&dir, 26).unwrap();
        assert_eq!(deleted, 1);
        assert!(remaining <= 26);
        assert!(!dir.join("2027-01-01_web_10.0.0.1_22_s1.log").exists());
        assert!(dir.join("2027-01-02_web_10.0.0.1_22_s1.log").exists());
        assert!(dir.join("2027-01-03_web_10.0.0.1_22_s1.log").exists());
        assert!(keep.exists());

        // 清空仅删除 .log 文件
        let cleared = store.clear_all().unwrap();
        assert_eq!(cleared, 2);
        assert_eq!(log_dir_usage(&dir), (0, 0));
        assert!(keep.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_max_mb_and_default_500() {
        assert_eq!(DEFAULT_AUTO_LOG_MAX_MB, 500);
        assert_eq!(parse_max_mb_setting(None), 500);
        assert_eq!(parse_max_mb_setting(Some("256")), 256);
        assert!(validate_max_mb(9).is_err());
        assert!(validate_max_mb(10).is_ok());
        assert!(validate_max_mb(10_240).is_ok());
        assert!(validate_max_mb(10_241).is_err());
    }
}
