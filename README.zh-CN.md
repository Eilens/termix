# Termix

[English](README.md) | 简体中文

Termix 是适用于 Windows、macOS 和 Linux 的桌面 SSH 客户端。你可以在同一个窗口管理主机、并排操作多个终端、通过跳板机连接内网、传输文件和查看 Linux 服务器指标。

[下载与版本记录](https://github.com/Eilens/termix/releases) · [快速上手](#快速上手) · [备份与迁移](#备份与迁移) · [从源码运行](#从源码运行) · [测试](#测试)

> **首次使用前请留意凭据存储。** 主密码加密默认关闭，保存的密码和私钥口令会以明文写入本机 SQLite 数据库。快速连接新主机成功后，Termix 也会尝试保存主机和登录密码。如需加密，请先打开「设置 → 安全与凭据加密 → 启用加密」。

## 快速上手

1. 在「主机」页点击「新建主机」，填写地址、端口和用户名，选择密码、本地私钥、**SSH Agent**（支持 Windows OpenSSH Agent / 1Password / Pageant 及 macOS/Linux `$SSH_AUTH_SOCK`）或 **交互 / MFA** 认证（支持多轮 OTP / 硬件令牌质询弹窗，应答不落盘）。可按主机单独勾选 **SSH Agent 转发（`-A`）**（默认关闭，仅建议在完全信任的主机上开启；Windows 使用 OpenSSH Agent 管道，macOS/Linux 使用 `$SSH_AUTH_SOCK`）。端口默认为 `22`，用户名留空时使用 `root`。
2. 点击「保存」建立主机条目，再从主机簿连接。也可以直接点击「连接」，或在搜索栏输入 `user@hostname:port` 快速连接。
3. 连接后，在终端底部使用「查找」「导出」「清屏」等工具。要传文件，切换到「SFTP」并选择已保存的主机。
4. 要使用本机命令行，点击主机页的「终端」。Windows 默认使用 PowerShell，macOS 默认使用 zsh，Linux 默认使用 bash。可在设置中切换 Shell。

**从 OpenSSH 导入。** 点击「主机 → 导入 Config」，预览本机 `~/.ssh/config`，勾选条目后导入「SSH Config」分组。导入器读取 `Host`、`HostName`、`User`、`Port` 和每个条目的首个 `IdentityFile`，跳过通配符和否定别名。已有的地址、端口、用户名组合默认不勾选。`Include`、`Match` 条件和 `ProxyJump` 不会自动应用，连接前请核对用户名和跳板机。

## 终端与会话

| 操作 | 用法 |
| --- | --- |
| 分屏与多工作区 | 将会话标签拖到终端区域，或使用分屏菜单。支持多个相互隔离的工作区、拖动分隔线自由调整比例（双击恢复等分）、双击窗格徽标临时最大化、保存工作区模板（仅存主机引用与比例，不含明文密码）以及在「主机」页一键恢复上次工作区。 |
| 广播输入 | 分屏时仅同步发送到当前工作区的可见窗格；非分屏且存在多个在线会话时开启广播会先弹窗确认。按钮显示目标数量，断线或正在关闭的会话不能发起广播。 |
| 断线重连 | 意外断线时保留原标签和历史输出。分屏内重连会原位替换旧窗格、保留其他在线窗格并沿用原标签名。可按主机可选配置 **自动接入 `tmux` 会话**（`[A-Za-z0-9._-]{1,64}`），连接或重连后自动恢复原远端会话；远端未安装 `tmux` 时平滑回退到默认 shell。堡垒机一次性会话需从堡垒机重新发起。 |
| 标签与粘贴防护 | 支持鼠标中键关闭标签、`Ctrl+Shift+T` 恢复最近关闭的已保存主机或本地终端标签（最多 10 条）、`Ctrl+滚轮` 缩放终端字体，以及多行文本粘贴前预览确认。 |
| 查找与日志 | 「查找」支持区分大小写，按 `Enter` 或 `Shift+Enter` 前后跳转。「导出」将当前缓冲区文本写入下载目录的 `.log` 文件。**自动轮转日志**（设置中默认开启）按 UTC 日期（`YYYY-MM-DD_*.log`）自动保存剥离 ANSI 后的 SSH 终端输出到应用数据目录 `logs/` 下，超过总容量上限（**默认 500 MB**，可配置 10–10240 MB）时自动从最旧日志开始清理。 |
| 关键词高亮 | 「高亮」标出错误、警告、成功状态及 IPv4 地址。使用 xterm.js 的装饰层，跳过已有样式的单元格和备用屏幕。 |
| 服务器监控 | 从主机簿打开 Linux SSH 会话后点击「监控」。每 3 秒通过当前连接采样 CPU、内存、根分区、负载、网络和运行时间。CPU 和网速需要两次采样。 |
| 命令片段 | 在「命令片段」中按组保存常用命令，在终端通过快捷命令栏或 Snippets 抽屉调用。 |

监控默认关闭，需要服务器允许额外的 SSH `exec` 通道并提供 Linux `/proc` 数据。本地终端、快速连接和堡垒机拉起的会话不显示监控。切换会话会重新采样，离开终端页或关闭监控会停止轮询。

### 默认快捷键

| 快捷键 | 操作 |
| --- | --- |
| `Ctrl+Shift+N` | 新建主机 |
| `Ctrl+Shift+P` / `Ctrl+K`（非终端） | 全局快速跳转命令面板 |
| `Ctrl+Shift+R` | 命令历史搜索与 Snippet 补全浮层 |
| `Ctrl+Shift+F` | 在终端中查找输出，在其他页面搜索主机 |
| `Ctrl+1` 至 `Ctrl+5` | 依次打开主机、SFTP、密钥链、端口转发、命令片段 |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | 切换到下一个或上一个会话 |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | 复制选中内容或粘贴（多行粘贴前会确认） |
| `Ctrl+Shift+T` | 恢复最近关闭的已保存主机 / 本地终端标签 |
| `Ctrl+Shift+S` | 展开或收起命令片段抽屉 |
| `Ctrl+Shift+W` | 关闭当前会话 |
| `Ctrl+,` | 打开设置，可自定义快捷键、主题、字体和滚动缓冲区 |

## 跳板机与端口转发

**多层跳板机。** 先保存最外层跳板机 A，再编辑主机 B，将「跳板机（可选 ProxyJump）」设为 A。如果目标 C 只能通过 B 访问，在 C 的配置中选择 B。连接 C 时，Termix 会依次经过 A 和 B。最多允许 5 层跳板，检测到循环会中止连接。删除跳板机前，请先修改引用它的主机。

主机簿连接、快速连接及其重连、SFTP 和本地端口转发都会使用所选跳板链。监控沿用当前终端连接。

**端口转发（`-L` / `-R` / `-D` SOCKS5）。** 在「端口转发」中新建规则，选择已保存的 SSH 主机和转发类型：**本地转发（`-L`）**、**远程转发（`-R`）** 或 **动态转发（`-D` SOCKS5）**，保存后点击「启动」。本地转发将本地端口映射到远端可达目标（如 `127.0.0.1:3307` → `127.0.0.1:3306`）；远程转发在 SSH 主机监听端口并回连本地服务（监听非回环地址需远端 `sshd` 开启 `GatewayPorts`）；动态转发在本地开启无认证 SOCKS5 代理（支持 IPv4 / 域名 / IPv6）。三种模式均支持多跳跳板机链。

## 文件传输

### SFTP

服务器需启用 SFTP 子系统。除了独立的「SFTP」页面外，也可以直接点击终端底部「文件」按钮打开侧边 SFTP 面板（随当前已保存 SSH 主机会话自动切换并记忆各主机目录）。两处均支持浏览目录、新建文件夹、重命名、下载、删除文件或空目录、新建文本文件，以及**双击文件（或点击「编辑」）打开在线文本编辑器**（支持最大 2 MiB 的 UTF-8 文本、`Ctrl+S` 原子保存并保留原文件权限）。

- **上传**可点击「上传」（支持多选）或把文件拖入列表。每个文件最大 64 MiB。切换主机或目录后，旧列表的响应会被丢弃。
- **同名覆盖**需要确认。Termix 先写入同目录临时文件，等待服务器确认写入和关闭，再替换目标。覆盖已有文件需要服务器支持 `posix-rename@openssh.com`。不支持时保留原文件，请换名上传。
- **下载**可选择本地目录，遇到同名文件时自动另取文件名。Linux 优先调用 `zenity` 或 `kdialog`，两者都不可用时回退到默认下载目录。

### ZMODEM

远端安装 `lrzsz` 后，可在 SSH 终端中运行 `rz` 选择本地文件上传，或运行 `sz 文件名` 下载远程文件。ZMODEM 通过当前终端会话传输，与 SFTP 页面分开使用。

## 备份与迁移

在「设置 → 备份与迁移」中点击「导出备份」，可按需设置 **备份加密密码**（至少 6 位）导出基于 **AES-256-GCM + Argon2id** 的 `termix-backup-*.enc.json` 加密备份文件（勾选「含密码」时强烈建议设置）。在目标设备点击「导入备份」即可选择 `.enc.json` 或旧版明文 `.json` 文件，加密备份会弹窗要求输入解密密码。

| 内容 | JSON 备份行为 |
| --- | --- |
| 主机、分组、跳板机关系、命令片段 | 默认包含。导入时重新映射跳板机 ID，按主机地址、端口、用户名和跳板机组合合并。已有主机及其凭据保持原样。 |
| 主机密码和私钥口令 | 默认不包含。勾选「含密码」并设置备份密码时会加密封装进 `.enc.json`；若留空密码则会二次确认后以**明文**写入 JSON。 |
| 私钥文件 | 仅保存路径。迁移后需另行复制私钥并核对路径。 |
| 独立密钥链条目、已知主机指纹、转发规则、日志和应用设置 | 不包含。请在新设备上单独配置或核对。 |

导入带凭据的备份前，若目标设备已启用主密码加密，请先解锁。跳板机引用缺失、循环或超过 5 层时，整次导入会回滚。旧版备份若未记录跳板机关联，需要手动补配。

**分享前请检查文件内容。** 即使没有勾选「含密码」，JSON 仍包含主机地址、用户名和命令片段原文。终端导出的日志也可能包含敏感输出。

## 本地数据与安全

- **主密码**使用 Argon2id 派生密钥，以 AES-256-GCM 加密 `secrets` 和 `keychain` 表的凭据字段。启用时会迁移已有凭据，关闭加密后恢复明文存储。主机信息、命令片段、日志及导出的文件不在加密范围内。
- **主机指纹**采用首次使用时信任（TOFU）。首次连接时记录服务器公钥的 SHA256 指纹，后续指纹变化会阻止连接。请先通过可信渠道核实新指纹。确认服务器已更换密钥后，在「已知主机」中仅删除对应条目，再重新连接。
- **前端资源**随应用打包。[Tauri 配置](src-tauri/tauri.conf.json) 启用了内容安全策略（CSP），脚本和前端连接默认限于同源。

| 系统 | SQLite 数据库位置 |
| --- | --- |
| Windows | `%APPDATA%\com.termix.app\hosts.db` |
| macOS | `~/Library/Application Support/com.termix.app/hosts.db` |
| Linux | `$XDG_DATA_HOME/com.termix.app/hosts.db`，默认 `~/.local/share/com.termix.app/hosts.db` |

## 堡垒机与命令行启动

Termix 能解析 PuTTY 和 Xshell 风格的 SSH 启动参数。若堡垒机允许指定本地客户端，请将程序路径指向 `termix.exe`，按实际参数模板选择调用方式。以下为 Windows 示例，使用时替换地址、用户和密钥路径。

```powershell
.\termix.exe -ssh -P 2222 -l admin -i "C:\keys\id_ed25519" server.example
.\termix.exe -url "ssh://admin@server.example:2222"
.\termix.exe "ssh://admin@server.example:2222"
```

- 不传启动参数时进入主界面。连接参数未提供用户名或端口时，默认使用 `root` 和 `22`。
- 支持 `-pw` 和 URL 中的密码字段。未提供密码时依次读取 `SSH_PASSWORD`、`SSH_PASS`。指定 `-i` 时，密码用作私钥口令。主机编辑窗口的私钥模式目前只提供路径输入框。
- 堡垒机启动默认启用 `--interactive-only`，建立交互式 Shell。启动请求只消费一次，临时主机和票据不会写入主机簿或主机凭据表。已知主机指纹和连接日志仍可保存在本地。
- `--no-interactive-only` 可关闭该模式标记。解析器能识别 `-L`、`-R`、`-D` 和 `ProxyCommand` 等参数，但当前启动流程不会据此创建转发或执行代理命令。需要跳板链时请在主机簿配置。
- 缺少目标主机或端口无效等参数错误会以代码 `1` 退出。SSH 连接失败由界面提示，请勿依赖固定的连接失败退出码。

避免在脚本或 URL 中硬编码真实密码。命令行参数可能出现在进程列表或终端历史中，应用内的日志脱敏无法清除这些记录。

### 可选的 Windows `ssh://` 协议关联

如果希望用 Termix 打开 `ssh://` 链接，可将以下内容保存为 `register-ssh-scheme.reg`，替换为实际安装路径后导入。这会更改当前用户的 SSH 协议关联。

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\ssh]
@="URL:SSH Protocol"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\ssh\shell\open\command]
@="\"C:\\path\\to\\termix.exe\" \"%1\""
```

## 从源码运行

后端使用 Rust、Tauri 2、russh、russh-sftp 和 rusqlite。前端使用原生 HTML、CSS、JavaScript 和本地打包的 xterm.js，无需单独启动前端开发服务器。

安装 Rust stable 和 Node.js（构建工作流使用 Node.js 20）。按平台准备本地构建工具后，在仓库根目录执行以下命令。

| 平台 | 构建准备 | 默认本地 Shell |
| --- | --- | --- |
| Windows | Rust MSVC 工具链、Visual Studio C++ 构建工具、WebView2、CMake、NASM | PowerShell，另可选 cmd、pwsh 或 WSL |
| macOS | Xcode Command Line Tools 和 CMake，应用最低系统版本配置为 macOS 11 | zsh，另可选 bash、sh 或 pwsh |
| Linux | WebKitGTK 4.1 和下列构建依赖 | bash，另可选 zsh、sh 或 pwsh |

Ubuntu / Debian 的依赖安装示例与 [Linux 构建工作流](.github/workflows/build-linux.yml) 一致。

```bash
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev patchelf cmake
```

Linux 桌面剪贴板可使用 Wayland 的 `wl-copy` / `wl-paste` 或 X11 的 `xclip` / `xsel`。

```sh
npm ci
npm run dev
```

只需调试运行时，也可以直接执行 `cargo run --manifest-path src-tauri/Cargo.toml`。执行 `npm run build` 可为当前平台打包，默认输出到 `src-tauri/target/release/bundle/`。

## 测试

在仓库根目录运行。前端测试使用 Node.js 内置的测试运行器，SSH 集成测试会在本机回环地址启动临时服务器。

```sh
node --check src/main.js
node --check src/i18n.js
node --test tests/frontend.test.cjs
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

| 测试 | 覆盖场景 |
| --- | --- |
| [Rust 单元测试](src-tauri/src/) | 凭据加密与迁移、备份去重和回滚、SFTP 写入和关闭应答、路径校验、监控样本解析、ZMODEM、命令行解析及更新包选择 |
| [SSH 集成测试](src-tauri/tests/ssh_integration.rs) | 密码认证、PTY、回显、指纹变化、两层跳板连接及主机簿读写 |
| [前端回归测试](tests/frontend.test.cjs) | 目录和监控请求乱序、覆盖确认、模拟拖放、快速连接与重连、断线广播拦截、xterm.js 高亮 |

前端测试模拟了页面和 Tauri 调用。发布前请另行验证从 Windows 资源管理器拖入文件，以及在实际 SFTP 服务器上上传、下载、取消覆盖和处理不支持原子替换的情况。

## 项目结构

| 路径 | 用途 |
| --- | --- |
| [src/](src/) | 页面、样式、会话交互、中文与英文文案、xterm.js 资源 |
| [lib.rs](src-tauri/src/lib.rs) | Tauri 命令、会话管理、本地终端、端口转发和平台适配 |
| [ssh.rs](src-tauri/src/ssh.rs) · [extras.rs](src-tauri/src/extras.rs) | SSH 握手与认证、跳板链、SFTP、监控采样、JSON 备份 |
| [db.rs](src-tauri/src/db.rs) · [vault.rs](src-tauri/src/vault.rs) | SQLite 数据模型、迁移和主密码加密 |
| [bastion.rs](src-tauri/src/bastion.rs) · [zmodem.rs](src-tauri/src/zmodem.rs) | 堡垒机启动参数和终端文件传输 |
| [updater.rs](src-tauri/src/updater.rs) | 版本比较、发布包选择和更新检查 |

## 版本检查与发布

默认启动后通过系统 `curl` 查询 [GitHub 最新正式版本](https://github.com/Eilens/termix/releases/latest)。在「设置 → 关于与版本更新」中可手动检查或关闭自动检查。发现更新时，应用按操作系统和架构选择下载链接，找不到合适的安装包时打开发布页。安装需由用户完成。

以下工作流都配置了 AMD64 和 ARM64 两个构建目标，可手动触发，也会在推送 `v*` 标签时运行。

| 工作流 | AMD64 | ARM64 | 产物 |
| --- | --- | --- | --- |
| [Windows](.github/workflows/build-windows.yml) | `x86_64-pc-windows-msvc` | `aarch64-pc-windows-msvc` | `.exe`、`.msi` |
| [macOS](.github/workflows/build-macos.yml) | `x86_64-apple-darwin` | `aarch64-apple-darwin` | `.app`、`.dmg` |
| [Linux](.github/workflows/build-linux.yml) | `x86_64-unknown-linux-gnu` | `aarch64-unknown-linux-gnu` | `.deb`、`.rpm`、`.AppImage` |

1. 同步更新 [Cargo.toml](src-tauri/Cargo.toml) 和 [tauri.conf.json](src-tauri/tauri.conf.json) 中的应用版本号，运行 `cargo check --manifest-path src-tauri/Cargo.toml` 并检查 `Cargo.lock` 的变化。
2. 运行测试并提交版本变更。为该提交创建匹配的标签（例如 `v0.2.0`）并推送。
3. 从 GitHub Actions 下载并核对构建产物。工作流只上传构建产物，维护者需另行创建正式 Release 并附上安装包。文件名中保留架构标记，便于客户端识别。

## License

[MIT](LICENSE)

> AI生成
