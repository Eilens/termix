# Termix

用 Rust 构建的跨平台 SSH 终端客户端（原名 Termius Lite）：桌面终端 + 主机管理，支持 Windows 与 macOS。

- **技术栈**：Tauri 2 + russh 0.66 + xterm.js 5.5 + rusqlite（内嵌 SQLite）+ keyring（系统凭据管理器）
- **前端**：纯原生 HTML/CSS/JS，零外部 JS 依赖，xterm 以本地文件引入

## M1 功能（已完成）

- SSH 密码 / 私钥（含带口令私钥）认证
- PTY 交互式终端（xterm.js 渲染，支持 256 色、窗口自适应 resize）
- 多会话并发连接、会话列表管理

## M2 功能（本次新增）

| 功能 | 说明 |
| --- | --- |
| 主机簿 | SQLite 存储（`%APPDATA%\com.termix.app\hosts.db`，自动迁移旧版 `com.termius.lite` 数据），支持备注名、分组、编辑、删除 |
| 凭据安全 | 密码 / 私钥口令写入 **Windows 凭据管理器**（系统钥匙串），不落数据库、不回传前端；编辑时留空 = 不修改 |
| known_hosts 校验 | TOFU 模式：首次连接记录服务器公钥指纹（SHA256）；指纹变化即拒绝连接并提示原/新指纹，防中间人 |
| 一键连接 | 主机簿条目一键发起连接，凭据由后端直接从钥匙串读取 |
| 会话安全 | 空闲 600 秒无数据时断开提示（russh inactivity_timeout） |

## 运行

```powershell
# 前置：Rust 1.93+（MSVC）、Node 20+、NASM（aws-lc 需要）
cd termix
npm install        # 仅安装 @tauri-apps/cli
npm run dev        # 开发模式运行
npm run build      # 产出安装包（src-tauri/target/release/bundle/）
```

> 免 Node 的调试运行：`cd src-tauri && cargo run`（前端为静态文件，无需 dev server）。

### macOS 运行与打包

已支持 macOS 11+（Apple Silicon & Intel）：
- 本地终端自动适配 `zsh` / `bash` / `sh` / `pwsh`（换行符自动切换为 `\n`，不再依赖 Windows Shell）。
- `sz` 文件下载自动调用 macOS 原生 Finder 目录选择框（`osascript`）；文件定位自动调用 `open -R`。
- 多窗口打开（`open_new_window`）在 `.app` Bundle 下使用 `open -n` 拉起独立实例。
- 应用图标已包含 [icon.icns](src-tauri/icons/icon.icns)（16~1024px PNG 编码），字体自动兼容 `SF Mono` / `Menlo` / `PingFang SC`，快捷键自动显示 `⌘`。

```bash
# macOS 前置：Xcode Command Line Tools、Rust 1.93+、Node 20+、cmake（aws-lc-rs 需要）
xcode-select --install
brew install cmake

cd termix
npm install
npm run dev        # 开发运行
npm run build      # 产出 .app 与 .dmg（src-tauri/target/release/bundle/）
```

> 若无本机 Mac，仓库内已提供 GitHub Actions 打包工作流 `.github/workflows/build-macos.yml`（可同时构建 Apple Silicon 与 Intel 两种 `.dmg`）。

### Linux 运行与打包

已支持 Linux（Ubuntu 22.04+ / Debian / Fedora 等主流发行版）：
- 本地终端自动适配 `bash` / `zsh` / `sh` / `pwsh`（自动设置 `TERM=xterm-256color` 与 `\n` 换行）。
- 剪贴板自动兼容 `wl-paste`/`wl-copy`（Wayland）、`xclip`、`xsel`（X11）。
- `sz` 下载目录选择优先调用 `zenity`（GNOME/GTK）或 `kdialog`（KDE），未安装时回退到 `~/Downloads`。
- 文件定位自动调用 `xdg-open`；应用图标已包含 `512x512` 的 [icon.png](src-tauri/icons/icon.png)。

```bash
# Ubuntu / Debian 前置依赖（含 Tauri 2 WebKitGTK 4.1 与 aws-lc-rs 所需的 cmake）
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev patchelf cmake

cd termix
npm install
npm run dev        # 开发运行
npm run build      # 产出 .deb / .rpm / .AppImage（src-tauri/target/release/bundle/）
```

> 若无本机 Linux，仓库内已提供 GitHub Actions 打包工作流 `.github/workflows/build-linux.yml`（同时构建 `amd64` 与 `arm64` 的 `.deb` / `.rpm` / `.AppImage`）。

### 平台与架构支持矩阵（AMD64 / ARM64）

| 操作系统 | AMD64 (`x86_64`) | ARM64 (`aarch64`) | GitHub Actions 工作流 |
| --- | --- | --- | --- |
| **Windows** | `x86_64-pc-windows-msvc` (`.exe` / `.msi`) | `aarch64-pc-windows-msvc` (`.exe` / `.msi`) | `.github/workflows/build-windows.yml` |
| **macOS** | `x86_64-apple-darwin` (`.dmg` / `.app`) | `aarch64-apple-darwin` (`.dmg` / `.app`) | `.github/workflows/build-macos.yml` |
| **Linux** | `x86_64-unknown-linux-gnu` (`.deb` / `.rpm` / `.AppImage`) | `aarch64-unknown-linux-gnu` (`.deb` / `.rpm` / `.AppImage`) | `.github/workflows/build-linux.yml` |

> 应用内自动更新检查（`src-tauri/src/updater.rs`）已按 **OS + 架构** 严格匹配下载包：不会把 `amd64`/`x64` 安装包推荐给 `arm64` 设备（反之亦然）；当对应架构资产暂未上传时，自动回退到 GitHub Release 页面。

## 功能验证（已在真机完成）

自动化集成测试（本地起 russh 测试服务器，打真实 SSH 流量）：`cargo test`

| 用例 | 结果 |
| --- | --- |
| 密码认证 + PTY + shell + 数据回显 + resize | ✅ |
| TOFU：首次连接记录 SHA256 指纹；一致时二次连接放行 | ✅ |
| 指纹变化 → 拒绝连接并提示新旧指纹（防中间人） | ✅ |
| 错误密码 → 认证被拒（握手阶段仍记录指纹） | ✅ |
| 主机簿 SQLite 增删改查（含分组、私钥路径更新） | ✅ |
| keyring 凭据写入/读回/删除（Windows 凭据管理器） | ✅ |

GUI 实机验证：应用启动 → 窗口正常 → 数据库自动创建（`%APPDATA%\com.termix.app\hosts.db`）→ 主机卡片由 `host_list` 命令从 SQLite 读出并渲染 → 前端 Playwright 模拟验证零 JS 错误。

**历史修复**：初版 vendor 的 xterm-addon-fit 是下载失败的 63 字节错误页，导致前端全崩、主机簿不渲染——已替换为官方 npm 包内容（`src/vendor/addon-fit.js`）。

## 项目结构

```
termix/
├── src/                      # 前端（原生 HTML/CSS/JS）
│   ├── index.html            # 布局：侧栏（快速连接/主机簿/会话）+ 终端区
│   ├── main.js               # 终端交互 + 主机簿逻辑
│   ├── style.css
│   └── vendor/               # xterm.js 本地资源
└── src-tauri/
    ├── Cargo.toml
    └── src/
        ├── main.rs           # 入口
        ├── lib.rs            # Tauri 命令层：SSH 会话桥接 + 主机簿 CRUD + known_hosts 管理
        ├── ssh.rs            # russh 核心：握手、TOFU 校验、密码/私钥认证、PTY shell
        └── db.rs             # SQLite：hosts 表（主机簿）、known_hosts 表
```

## 安全设计要点

1. **凭据零落盘**：明文凭据只存 Windows 凭据管理器；数据库与前端均不接触明文。
2. **TOFU 防中间人**：服务器公钥指纹变化（非首次）时直接拒绝连接，错误信息展示新旧指纹对比。若确认是服务器换密钥，删除 `%APPDATA%\com.termix.app\hosts.db` 中 `known_hosts` 记录（或整库）后重连。
3. **CSP 关闭说明**：`tauri.conf.json` 中 `csp: null`，仅本地静态资源，无外部网络加载面。

## 堡垒机适配配置说明

`termix.exe` 内置通用堡垒机拉起适配模块（`src-tauri/src/bastion.rs`），可被 **JumpServer、齐治、H3C、行云管家** 等企业堡垒机当作 PuTTY / Xshell 客户端唤起，无需修改堡垒机服务端。

### 支持的命令行格式（按优先级匹配）

| 优先级 | 格式 | 典型调用 | 说明 |
| --- | --- | --- | --- |
| 1 | PuTTY 风格 | `termix.exe -ssh -P 2222 -l admin 10.0.0.1` | 解析 host / port / user |
| 2 | PuTTY 带密码扩展 | `termix.exe -ssh user@host -pw secret -P 22` | 兼容 `user@host` 与 `-pw` |
| 3 | Xshell / URL 风格 | `termix.exe -url ssh://user:p%40ss@host:port` | 自动百分号解码 `@ # % :` 等特殊字符 |
| 4 | 裸 `ssh://` URL | `termix.exe "ssh://user@host:port"` | 支持自定义协议处理器拉起 |
| 5 | 无参数 / 未知参数 | `termix.exe` | 正常进入 GUI 模式，不阻塞启动 |

### 各堡垒机配置方式

- **JumpServer**：个人设置 → 终端客户端 → 协议/客户端选择「PuTTY」或「自定义」，将本地客户端路径指向 `C:\path\to\termix.exe`（若支持自定义参数，可配置 `-ssh -P {port} -l {username} -pw {password} {host}` 或 `-url ssh://{username}:{password}@{host}:{port}`）。
- **齐治堡垒机**：客户端设置 → SSH 工具路径中选择「PuTTY」或「Xshell」，将执行程序路径替换为 `termix.exe` 即可直接兼容 `-ssh -P ... -l ...` 或 `-url ssh://...`。
- **H3C / 行云管家**：在本地客户端管理中将 SSH/PuTTY/Xshell 关联程序路径改为 `termix.exe`，保持堡垒机默认参数模板即可。

### 关键行为与安全保障

- **仅交互模式（`--interactive-only`）**：通过堡垒机参数拉起时默认开启，仅建立单条 PTY shell 通道，不执行 `uname` 等 exec 探测，不自动打开 SFTP / 端口转发等额外通道；可用 `--no-interactive-only` 显式关闭。心跳使用 SSH 协议级 keepalive + TCP nodelay。
- **凭据零落盘 & 脱敏**：一次性密码/票据仅驻留内存，认证结束后立即 volatile 清零；不写入 SQLite `hosts` / `secrets` 表；日志自动将 `-pw`、URL 密码、`token=`、`ticket=`、`password=` 等脱敏为 `****`。
- **环境变量兜底**：未通过参数传入时，自动读取 `SSH_PASSWORD` / `SSH_PASS` 与 `SSH_PROXY_COMMAND` / `PROXY_COMMAND`。
- **退出码规范**：`0` 正常 · `1` 参数错误（如缺失 host、非法端口）· `2` 连接失败。

### 可选：注册 Windows `ssh://` URL Scheme

将以下内容保存为 `register-ssh-scheme.reg`（替换实际路径后双击导入）：

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\ssh]
@="URL:SSH Protocol"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\ssh\shell\open\command]
@="\"C:\\path\\to\\termix.exe\" \"%1\""
```

## 版本管理与自动更新

应用启动后会自动静默请求 GitHub Releases API（`https://api.github.com/repos/Eilens/termix/releases/latest`），按 SemVer 比较版本号：
- 若发现新版本，顶部自动弹出更新提示条（支持查看更新说明、按当前系统与架构自动匹配 `.exe`/`.msi`/`.dmg`/`.AppImage`/`.deb` 下载链接、或「忽略此版本」）。
- 也可在 **设置 → 关于与版本更新** 中查看当前版本、手动点击 **检查更新** 或开关自动检查。

### 发布新版本步骤

1. 同步修改版本号（三处保持一致）：
   - `package.json`（如需）
   - `src-tauri/Cargo.toml` → `version = "0.2.0"`
   - `src-tauri/tauri.conf.json` → `"version": "0.2.0"`
2. 提交并打标签推送：
   ```bash
   git add -A
   git commit -m "chore: release v0.2.0"
   git tag v0.2.0
   git push origin main --tags
   ```
3. 在 GitHub **Releases** 页面创建正式 Release（tag `v0.2.0`，非 draft/prerelease）并上传各平台安装包，已安装客户端即会自动提示更新。

## 后续路线（M3+）

- SFTP 文件传输（russh-sftp）
- 端口转发（本地/远程/动态 SOCKS）
- 跳板机链式连接
- Snippet 快捷命令片段
- 发布 Release 单文件 exe（`npm run build`）

## License

[MIT](LICENSE)

> AI生成
