use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub const GITHUB_REPO: &str = "Eilens/termix";
pub const RELEASES_PAGE_URL: &str = "https://github.com/Eilens/termix/releases";
pub const LATEST_RELEASE_API_URL: &str = "https://api.github.com/repos/Eilens/termix/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionInfo {
    pub version: String,
    pub repo: String,
    pub releases_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub no_release: bool,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub html_url: String,
    pub download_url: String,
    pub asset_name: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// 去掉版本号前缀 `v`/`V` 并返回干净的版本字符串。
pub fn normalize_version(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(|c| c == 'v' || c == 'V')
        .to_string()
}

/// 解析简化 SemVer：`MAJOR.MINOR.PATCH[-pre.release][+build]`。
#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    nums: Vec<u64>,
    pre: Option<Vec<PreId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Num(u64),
    Text(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
            (PreId::Num(_), PreId::Text(_)) => Ordering::Less,
            (PreId::Text(_), PreId::Num(_)) => Ordering::Greater,
            (PreId::Text(a), PreId::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let s = normalize_version(raw);
    let s = s.split('+').next()?.trim();
    if s.is_empty() {
        return None;
    }
    let (core, pre_str) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    let mut nums = Vec::new();
    for part in core.split('.') {
        if part.is_empty() {
            return None;
        }
        nums.push(part.parse::<u64>().ok()?);
    }
    while nums.len() < 3 {
        nums.push(0);
    }
    let pre = pre_str.map(|p| {
        p.split('.')
            .map(|id| match id.parse::<u64>() {
                Ok(n) => PreId::Num(n),
                Err(_) => PreId::Text(id.to_ascii_lowercase()),
            })
            .collect()
    });
    Some(SemVer { nums, pre })
}

/// 比较两个版本号；若 `latest > current` 返回 `true`。
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => {
            let max_len = c.nums.len().max(l.nums.len());
            for i in 0..max_len {
                let cv = *c.nums.get(i).unwrap_or(&0);
                let lv = *l.nums.get(i).unwrap_or(&0);
                match lv.cmp(&cv) {
                    Ordering::Greater => return true,
                    Ordering::Less => return false,
                    Ordering::Equal => {}
                }
            }
            match (&c.pre, &l.pre) {
                (Some(_), None) => true,  // 正式版 > 预发布版
                (None, Some(_)) => false, // 预发布版 < 正式版
                (None, None) => false,
                (Some(cp), Some(lp)) => lp > cp,
            }
        }
        _ => normalize_version(latest) != normalize_version(current) && !latest.trim().is_empty(),
    }
}

fn matches_arch(name_lower: &str, is_arm: bool) -> (bool, bool) {
    let has_arm = name_lower.contains("aarch64")
        || name_lower.contains("arm64")
        || name_lower.contains("apple");
    let has_amd64 = name_lower.contains("x86_64")
        || name_lower.contains("amd64")
        || name_lower.contains("x64")
        || name_lower.contains("intel");
    if is_arm {
        (has_arm, has_amd64 && !has_arm)
    } else {
        (has_amd64, has_arm && !has_amd64)
    }
}

/// 根据当前操作系统与架构从 Release 资产列表中挑出最匹配的下载链接（兼容 AMD64 / ARM64）。
fn pick_best_asset<'a>(assets: &'a [GhAsset], os: &str, arch: &str) -> Option<&'a GhAsset> {
    if assets.is_empty() {
        return None;
    }
    let is_arm = arch == "aarch64" || arch == "arm64";
    let score = |a: &GhAsset| -> i32 {
        let name = a.name.to_ascii_lowercase();
        let mut s = 0;
        match os {
            "windows" => {
                if name.ends_with(".exe") {
                    s += 10;
                } else if name.ends_with(".msi") {
                    s += 8;
                } else {
                    return -1;
                }
                if name.contains("setup") || name.contains("nsis") {
                    s += 2;
                }
            }
            "macos" => {
                if name.ends_with(".dmg") {
                    s += 10;
                } else if name.ends_with(".app.tar.gz") || name.ends_with(".zip") {
                    s += 6;
                } else {
                    return -1;
                }
            }
            _ => {
                if name.ends_with(".appimage") {
                    s += 10;
                } else if name.ends_with(".deb") {
                    s += 8;
                } else if name.ends_with(".rpm") {
                    s += 6;
                } else {
                    return -1;
                }
            }
        }
        let (matched, mismatched) = matches_arch(&name, is_arm);
        if matched {
            s += 20;
        } else if name.contains("universal") {
            s += 12;
        } else if mismatched {
            // 明确是另一种架构时跳过，避免把 x64 包推荐给 arm64（或反之）
            return -1;
        }
        s
    };

    assets
        .iter()
        .filter_map(|a| {
            let sc = score(a);
            if sc > 0 { Some((sc, a)) } else { None }
        })
        .max_by_key(|(sc, _)| *sc)
        .map(|(_, a)| a)
}

/// 校验外部 URL 是否为受信任的 GitHub HTTPS 地址，防止异常响应诱导打开钓鱼链接。
fn is_trusted_github_url(raw: &str) -> bool {
    let s = raw.trim();
    if s.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"') {
        return false;
    }
    let Some(rest) = s.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(&['/', '?', '#'][..])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "github.com"
        || host == "api.github.com"
        || host.ends_with(".githubusercontent.com")
}

pub fn parse_release_json(current_version: &str, json_body: &str, os: &str, arch: &str) -> Result<UpdateCheckResult, String> {
    let rel: GhRelease = serde_json::from_str(json_body)
        .map_err(|e| format!("解析 GitHub Release 数据失败: {e}"))?;
    if rel.draft || rel.prerelease {
        return Ok(UpdateCheckResult {
            current_version: current_version.to_string(),
            latest_version: None,
            has_update: false,
            no_release: true,
            release_name: None,
            release_notes: None,
            published_at: None,
            html_url: RELEASES_PAGE_URL.to_string(),
            download_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            error: None,
        });
    }

    let latest_clean = normalize_version(&rel.tag_name);
    let has_update = is_newer_version(current_version, &latest_clean);
    let html_url = rel
        .html_url
        .filter(|u| is_trusted_github_url(u))
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());
    let best_asset = pick_best_asset(&rel.assets, os, arch)
        .filter(|a| is_trusted_github_url(&a.browser_download_url));

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: Some(latest_clean),
        has_update,
        no_release: false,
        release_name: rel.name.or_else(|| Some(rel.tag_name.clone())),
        release_notes: rel.body,
        published_at: rel.published_at,
        download_url: best_asset
            .map(|a| a.browser_download_url.clone())
            .unwrap_or_else(|| html_url.clone()),
        asset_name: best_asset.map(|a| a.name.clone()),
        html_url,
        error: None,
    })
}

pub fn version_info() -> VersionInfo {
    VersionInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        repo: GITHUB_REPO.to_string(),
        releases_url: RELEASES_PAGE_URL.to_string(),
    }
}

/// 调用系统内置 `curl` 请求 GitHub Releases API（零额外 Rust 依赖，自动复用系统证书与代理）。
pub fn check_github_update() -> UpdateCheckResult {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "curl" };
    let mut cmd = std::process::Command::new(curl_bin);
    cmd.args([
        "-sS",
        "-L",
        "--max-time",
        "10",
        "--max-filesize",
        "2097152",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: Termix/{current}"),
        "-w",
        "\n__HTTP_STATUS__:%{http_code}",
        LATEST_RELEASE_API_URL,
    ]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            return UpdateCheckResult {
                current_version: current,
                latest_version: None,
                has_update: false,
                no_release: false,
                release_name: None,
                release_notes: None,
                published_at: None,
                html_url: RELEASES_PAGE_URL.to_string(),
                download_url: RELEASES_PAGE_URL.to_string(),
                asset_name: None,
                error: Some(format!("无法调用 curl 检查更新: {e}")),
            };
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            no_release: false,
            release_name: None,
            release_notes: None,
            published_at: None,
            html_url: RELEASES_PAGE_URL.to_string(),
            download_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            error: Some(if stderr.is_empty() {
                "请求 GitHub 更新接口失败，请检查网络".to_string()
            } else {
                format!("检查更新失败: {stderr}")
            }),
        };
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let (body, status_code) = match raw.rsplit_once("\n__HTTP_STATUS__:") {
        Some((b, code)) => (b.trim(), code.trim().parse::<u16>().unwrap_or(0)),
        None => (raw.trim(), 0),
    };

    if status_code == 404 {
        return UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            no_release: true,
            release_name: None,
            release_notes: None,
            published_at: None,
            html_url: RELEASES_PAGE_URL.to_string(),
            download_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            error: None,
        };
    }
    if status_code != 200 {
        return UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            no_release: false,
            release_name: None,
            release_notes: None,
            published_at: None,
            html_url: RELEASES_PAGE_URL.to_string(),
            download_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            error: Some(format!("GitHub 返回异常状态码: HTTP {status_code}")),
        };
    }

    match parse_release_json(&current, body, std::env::consts::OS, std::env::consts::ARCH) {
        Ok(res) => res,
        Err(e) => UpdateCheckResult {
            current_version: current,
            latest_version: None,
            has_update: false,
            no_release: false,
            release_name: None,
            release_notes: None,
            published_at: None,
            html_url: RELEASES_PAGE_URL.to_string(),
            download_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            error: Some(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparisons() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0-beta.2"));
        assert!(is_newer_version("0.2.0-beta.2", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1"));
        assert!(is_newer_version("1.2", "1.2.1"));
    }

    #[test]
    fn parse_release_picks_platform_asset() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "name": "Termix v0.2.0",
            "body": "- Added updater",
            "html_url": "https://github.com/Eilens/termix/releases/tag/v0.2.0",
            "published_at": "2026-12-30T10:00:00Z",
            "assets": [
                { "name": "Termix_0.2.0_x64-setup.exe", "browser_download_url": "https://github.com/Eilens/termix/releases/download/v0.2.0/Termix_0.2.0_x64-setup.exe" },
                { "name": "Termix_0.2.0_arm64-setup.exe", "browser_download_url": "https://github.com/Eilens/termix/releases/download/v0.2.0/Termix_0.2.0_arm64-setup.exe" },
                { "name": "Termix_0.2.0_aarch64.dmg", "browser_download_url": "https://github.com/Eilens/termix/releases/download/v0.2.0/Termix_0.2.0_aarch64.dmg" },
                { "name": "Termix_0.2.0_x64.dmg", "browser_download_url": "https://github.com/Eilens/termix/releases/download/v0.2.0/Termix_0.2.0_x64.dmg" },
                { "name": "Termix_0.2.0_amd64.AppImage", "browser_download_url": "https://objects.githubusercontent.com/termix/Termix_0.2.0_amd64.AppImage" },
                { "name": "Termix_0.2.0_aarch64.AppImage", "browser_download_url": "https://objects.githubusercontent.com/termix/Termix_0.2.0_aarch64.AppImage" }
            ]
        }"#;

        let win_x64 = parse_release_json("0.1.0", json, "windows", "x86_64").unwrap();
        assert!(win_x64.has_update);
        assert_eq!(win_x64.asset_name.as_deref(), Some("Termix_0.2.0_x64-setup.exe"));

        let win_arm = parse_release_json("0.1.0", json, "windows", "aarch64").unwrap();
        assert_eq!(win_arm.asset_name.as_deref(), Some("Termix_0.2.0_arm64-setup.exe"));

        let mac_arm = parse_release_json("0.1.0", json, "macos", "aarch64").unwrap();
        assert_eq!(mac_arm.asset_name.as_deref(), Some("Termix_0.2.0_aarch64.dmg"));

        let mac_x64 = parse_release_json("0.1.0", json, "macos", "x86_64").unwrap();
        assert_eq!(mac_x64.asset_name.as_deref(), Some("Termix_0.2.0_x64.dmg"));

        let linux_x64 = parse_release_json("0.1.0", json, "linux", "x86_64").unwrap();
        assert_eq!(linux_x64.asset_name.as_deref(), Some("Termix_0.2.0_amd64.AppImage"));

        let linux_arm = parse_release_json("0.1.0", json, "linux", "aarch64").unwrap();
        assert_eq!(linux_arm.asset_name.as_deref(), Some("Termix_0.2.0_aarch64.AppImage"));

        // Never recommend mismatched arch installer when only the other arch exists
        let only_amd64 = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/Eilens/termix/releases/tag/v0.2.0",
            "assets": [
                { "name": "Termix_0.2.0_amd64.AppImage", "browser_download_url": "https://github.com/Eilens/termix/releases/download/v0.2.0/Termix_0.2.0_amd64.AppImage" }
            ]
        }"#;
        let arm_fallback = parse_release_json("0.1.0", only_amd64, "linux", "aarch64").unwrap();
        assert!(arm_fallback.asset_name.is_none());
        assert_eq!(arm_fallback.download_url, "https://github.com/Eilens/termix/releases/tag/v0.2.0");

        let up_to_date = parse_release_json("0.2.0", json, "windows", "x86_64").unwrap();
        assert!(!up_to_date.has_update);

        // Untrusted asset URL must be rejected and fall back to html_url
        let evil = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://evil.example/fake",
            "assets": [
                { "name": "Termix_0.3.0_x64-setup.exe", "browser_download_url": "https://evil.example/malware.exe" }
            ]
        }"#;
        let blocked = parse_release_json("0.1.0", evil, "windows", "x86_64").unwrap();
        assert_eq!(blocked.html_url, RELEASES_PAGE_URL);
        assert_eq!(blocked.download_url, RELEASES_PAGE_URL);
        assert!(blocked.asset_name.is_none());
    }
}
