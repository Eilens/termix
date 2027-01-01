# Termix

English | [简体中文](README.zh-CN.md)

Termix is a desktop SSH client for Windows, macOS, and Linux. Manage hosts, work in split terminals side by side, reach internal networks through jump hosts, transfer files, and inspect Linux server metrics from a single window.

[Releases & Changelog](https://github.com/Eilens/termix/releases) · [Quick Start](#quick-start) · [Backup & Migration](#backup--migration) · [Run from Source](#run-from-source) · [Testing](#testing)

> **Note on credential storage before first use.** Master password encryption is disabled by default, so saved passwords and private key passphrases are written in plaintext to the local SQLite database. After a successful quick connect to a new host, Termix also attempts to save the host and login password. To encrypt stored credentials, go to **Settings → Security & Encryption → Enable** first.

## Quick Start

1. On the **Hosts** page, click **New host**, enter the address, port, and username, and choose password, local private key, **SSH Agent** (Windows OpenSSH Agent / 1Password / Pageant and macOS/Linux `$SSH_AUTH_SOCK`), or **Keyboard-Interactive / MFA** authentication (multi-round OTP/token prompt dialog; answers are never stored). Optionally enable **SSH Agent Forwarding (`-A`)** per host (disabled by default; only enable on trusted hosts; uses Windows OpenSSH Agent named pipe or `$SSH_AUTH_SOCK`). Port defaults to `22` and username defaults to `root`.
2. Click **Save** to add the host entry, then connect from the host list. You can also click **Connect** directly, or enter `user@hostname:port` in the search bar to quick connect.
3. Once connected, use **Find**, **Export**, **Clear**, and other tools in the terminal toolbar. To transfer files, switch to **SFTP** and select a saved host.
4. For a local shell, click **Terminal** on the **Hosts** page. Defaults are PowerShell on Windows, zsh on macOS, and bash on Linux. You can change the shell in **Settings**.

**Import from OpenSSH.** Click **Hosts → Import Config** to preview your local `~/.ssh/config`, select entries, and import them into the `SSH Config` group. The importer reads `Host`, `HostName`, `User`, `Port`, and the first `IdentityFile` per entry, skipping wildcards and negated aliases. Existing address, port, and username combinations are unchecked by default. `Include`, `Match` conditions, and `ProxyJump` are not applied automatically—verify usernames and jump hosts before connecting.

## Terminal & Sessions

| Feature | Usage |
| --- | --- |
| Split panes & workspaces | Drag a session tab into the terminal area or use the split menu. Supports multiple isolated workspaces, resizable dividers (double-click to reset to 50/50), double-click pane badge to temporarily maximize, saved workspace templates, and one-click last-workspace restore on the **Hosts** page. |
| Broadcast input | Click **Broadcast** to send typing and paste to visible panes when split (isolated to the active workspace), or all connected sessions after confirmation when not split. The button shows the target count. Disconnected or closing sessions cannot initiate broadcast. |
| Reconnect | Keeps the tab and scrollback history on unexpected disconnects. Reconnecting inside a split replaces the dead pane in-place while preserving sibling panes and reusing the original display name. Optional per-host **auto-attach `tmux` session** (`[A-Za-z0-9._-]{1,64}`) reattaches smoothly on connect/reconnect and falls back to the default shell when `tmux` is not installed. One-time bastion sessions must be relaunched from the bastion host. |
| Tab & paste safety | Middle-click closes a tab, `Ctrl+Shift+T` reopens the last closed saved/local tab (up to 10), `Ctrl+wheel` zooms terminal font size, and pasting multi-line text previews lines for confirmation before sending. |
| Find & export logs | **Find** supports case sensitivity with `Enter` / `Shift+Enter` to jump between matches. **Export** saves the current buffer as a `.log` file in your Downloads folder. **Auto-rotated logs** (enabled by default in **Settings**) automatically save ANSI-stripped SSH output by UTC date (`YYYY-MM-DD_*.log`) under the app data `logs/` folder, pruning oldest files first when total size exceeds the configurable cap (**default 500 MB**, range 10–10240 MB). |
| Keyword highlighting | **Highlight** marks error, warning, and success keywords as well as IPv4 addresses. Uses xterm.js decorations and skips cells that already have styling as well as the alternate screen. |
| Server monitor | Open a Linux SSH session from the host list and click **Monitor**. Samples CPU, memory, root disk usage, load average, network throughput, and uptime every 3 seconds over the existing connection. CPU and network speed require two samples. |
| Snippets | Save grouped commands on the **Snippets** page and run them from the quick command bar or the **Snippets** drawer inside the terminal. |

The server monitor is off by default and requires the server to allow an extra SSH `exec` channel and expose Linux `/proc` data. It is not shown for local terminals, quick connections, or bastion-launched sessions. Switching sessions resets sampling, and leaving the terminal view or turning off the monitor stops polling.

### Default Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+N` | New host |
| `Ctrl+Shift+P` / `Ctrl+K` (outside terminal) | Quick Switcher Command Palette |
| `Ctrl+Shift+R` | Command history & Snippet completion popup |
| `Ctrl+Shift+F` | Find in terminal output, or search hosts on other pages |
| `Ctrl+1` to `Ctrl+5` | Switch to Hosts, SFTP, Keychain, Port Forwarding, Snippets |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Switch to next or previous session |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy selection or paste (multi-line paste asks confirmation) |
| `Ctrl+Shift+T` | Reopen the last closed saved/local tab |
| `Ctrl+Shift+S` | Toggle the Snippets drawer |
| `Ctrl+Shift+W` | Close the current session |
| `Ctrl+,` | Open Settings (customize shortcuts, theme, font, and scrollback) |

## Jump Hosts & Port Forwarding

**Multi-hop jump hosts.** Save the outermost bastion host A first, then edit host B and set **Jump Host (optional ProxyJump)** to A. If target C is only reachable through B, select B in C's configuration. Connecting to C routes through A and then B. Up to 5 hops are allowed; cycles abort the connection. Update any dependent hosts before deleting a jump host.

Saved host connections, quick connect and its reconnect, SFTP, and local port forwarding all honor the configured jump chain. The server monitor reuses the active terminal connection.

**Port forwarding (`-L` / `-R` / `-D` SOCKS5).** Create a rule on the **Port Forwarding** page, pick a saved SSH host, choose **Local (`-L`)**, **Remote (`-R`)**, or **Dynamic SOCKS5 (`-D`)**, save, and click **Start**. Local forwarding maps a local port to a target reached from the SSH host (e.g. `127.0.0.1:3307` → `127.0.0.1:3306`); remote forwarding listens on the SSH host and relays connections back to your local service (binding non-loopback addresses requires `GatewayPorts` on `sshd`); dynamic forwarding opens a local no-auth SOCKS5 proxy (IPv4, domain, IPv6). All three honor the configured ProxyJump chain.

## File Transfer

### SFTP

The server must have the SFTP subsystem enabled. You can use either the full **SFTP** page or the terminal sidebar (**Files** button in the terminal status bar, which automatically follows the active saved SSH session and remembers each host's last path). Both views let you browse entries, create folders, rename items, download files, delete files and empty directories, and **double-click files (or click Edit)** to edit UTF-8 text files up to 2 MiB inline with `Ctrl+S` atomic saves that preserve original permissions.

- **Upload** using the upload button (supports multi-file selection) or by dragging files into the list. Maximum size is 64 MiB per file. Stale directory responses from previous hosts or paths are discarded when you switch context.
- **Overwriting existing files** requires confirmation. Termix writes to a temporary file in the same directory, waits for server write and close acknowledgements, and then replaces the target. Overwriting an existing file requires the server to support `posix-rename@openssh.com`; otherwise the original file is kept and you are prompted to upload under a different name.
- **Download** lets you pick a local folder and automatically chooses a unique filename on conflicts. On Linux, Termix tries `zenity` or `kdialog` first and falls back to the default Downloads folder if neither is available.

### ZMODEM

When `lrzsz` is installed on the remote host, run `rz` in the SSH terminal to upload a local file or `sz <filename>` to download a remote file. ZMODEM runs over the active terminal session separately from the SFTP page.

## Backup & Migration

In **Settings → Backup & Migration**, click **Export Backup**. You can optionally set an **encryption password** (at least 6 characters) to export an **AES-256-GCM + Argon2id** encrypted `termix-backup-*.enc.json` file (strongly recommended when **Include passwords** is checked). On the target device, click **Import Backup** and choose the `.enc.json` or legacy plaintext `.json` file; encrypted backups prompt for the password before importing.

| Data | JSON backup behavior |
| --- | --- |
| Hosts, groups, jump host links, snippets | Included by default. Import remaps jump host IDs and merges by address, port, username, and jump host. Existing hosts and their credentials are left untouched. |
| Host passwords & private key passphrases | Excluded by default. Checking **Include passwords** writes them inside the encrypted envelope if a backup password is set; leaving the backup password blank warns before writing **plaintext** JSON. |
| Private key files | Only the file path is saved. Copy private keys separately and verify paths after migration. |
| Standalone Keychain entries, known host fingerprints, port forwarding rules, logs, app settings | Excluded. Reconfigure or verify these separately on the new device. |

If master password encryption is enabled on the target device, unlock it before importing a backup that contains credentials. Missing jump references, cycles, or chains deeper than 5 hops roll back the entire import. Older backups without jump host links need to be reconfigured manually.

**Inspect the file before sharing.** Even without passwords included, the JSON contains host addresses, usernames, and raw snippet commands. Exported terminal logs may also contain sensitive output.

## Local Data & Security

- **Master password** derives a key with Argon2id and encrypts credential fields in the `secrets` and `keychain` tables using AES-256-GCM. Enabling migrates existing credentials; disabling restores plaintext storage. Host metadata, snippets, logs, and exported files are not encrypted.
- **Host fingerprints** use Trust On First Use (TOFU). The server's SHA256 public key fingerprint is recorded on first connection, and subsequent mismatches block the connection. Verify the new fingerprint through a trusted channel; once confirmed, remove only that entry under **Known Hosts** and reconnect.
- **Frontend assets** are bundled with the app. The [Tauri configuration](src-tauri/tauri.conf.json) enables a Content Security Policy (CSP) restricting scripts and frontend connections to same-origin by default.

| OS | SQLite database path |
| --- | --- |
| Windows | `%APPDATA%\com.termix.app\hosts.db` |
| macOS | `~/Library/Application Support/com.termix.app/hosts.db` |
| Linux | `$XDG_DATA_HOME/com.termix.app/hosts.db` (defaults to `~/.local/share/com.termix.app/hosts.db`) |

## Bastion Hosts & CLI Launch

Termix parses PuTTY- and Xshell-style SSH launch arguments. If your bastion host lets you specify a local client, point it to `termix.exe` and configure the argument template. Below are Windows examples—replace host, user, and key path with your own values.

```powershell
.\termix.exe -ssh -P 2222 -l admin -i "C:\keys\id_ed25519" server.example
.\termix.exe -url "ssh://admin@server.example:2222"
.\termix.exe "ssh://admin@server.example:2222"
```

- Running without arguments opens the main UI. Missing username or port defaults to `root` and `22`.
- Supports `-pw` and password fields in URLs. When omitted, reads `SSH_PASSWORD` and then `SSH_PASS`. With `-i`, the password is used as the private key passphrase. The host edit dialog currently only provides a path input for private keys.
- Bastion launches enable `--interactive-only` by default to open an interactive shell. Each launch request is consumed once; temporary hosts and tickets are not written to the host list or credential tables. Known host fingerprints and connection logs may still be saved locally.
- `--no-interactive-only` disables the flag. The parser recognizes `-L`, `-R`, `-D`, and `ProxyCommand`, but the current launch flow does not create forwards or execute proxy commands from them. Configure jump chains in the host list instead.
- Argument errors such as a missing host or invalid port exit with code `1`. SSH connection failures are reported in the UI; do not rely on a specific exit code for connection errors.

Avoid hardcoding real passwords in scripts or URLs. Command-line arguments can appear in process lists and shell history, which in-app log redaction cannot erase.

### Optional Windows `ssh://` Protocol Association

To open `ssh://` links with Termix, save the following as `register-ssh-scheme.reg`, replace the executable path, and import it. This changes the current user's `ssh://` protocol handler.

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\ssh]
@="URL:SSH Protocol"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\ssh\shell\open\command]
@="\"C:\\path\\to\\termix.exe\" \"%1\""
```

## Run from Source

The backend uses Rust, Tauri 2, russh, russh-sftp, and rusqlite. The frontend uses vanilla HTML, CSS, JavaScript, and bundled xterm.js—no separate frontend dev server is needed.

Install Rust stable and Node.js (CI uses Node.js 20). After preparing platform build dependencies, run the commands below from the repository root.

| Platform | Prerequisites | Default local shell |
| --- | --- | --- |
| Windows | Rust MSVC toolchain, Visual Studio C++ Build Tools, WebView2, CMake, NASM | PowerShell (also cmd, pwsh, or WSL) |
| macOS | Xcode Command Line Tools and CMake (minimum target configured as macOS 11) | zsh (also bash, sh, or pwsh) |
| Linux | WebKitGTK 4.1 and the build dependencies below | bash (also zsh, sh, or pwsh) |

Ubuntu / Debian dependency setup matches the [Linux build workflow](.github/workflows/build-linux.yml):

```bash
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev patchelf cmake
```

Linux clipboard support can use `wl-copy` / `wl-paste` on Wayland or `xclip` / `xsel` on X11.

```sh
npm ci
npm run dev
```

For backend-only debugging, you can also run `cargo run --manifest-path src-tauri/Cargo.toml`. Run `npm run build` to bundle for the current platform; artifacts are written to `src-tauri/target/release/bundle/`.

## Testing

Run from the repository root. Frontend tests use the built-in Node.js test runner, and SSH integration tests spin up temporary servers on localhost.

```sh
node --check src/main.js
node --check src/i18n.js
node --test tests/frontend.test.cjs
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

| Suite | Coverage |
| --- | --- |
| [Rust unit tests](src-tauri/src/) | Credential encryption and migration, backup deduplication and rollback, SFTP write/close acknowledgements, path validation, monitor sample parsing, ZMODEM, CLI parsing, and updater asset matching |
| [SSH integration tests](src-tauri/tests/ssh_integration.rs) | Password auth, PTY, echo, fingerprint mismatch, two-hop jump host chain, and host book persistence |
| [Frontend regression tests](tests/frontend.test.cjs) | Out-of-order directory and monitor responses, overwrite confirmation, simulated drag-and-drop, quick connect and reconnect, disconnected broadcast blocking, and xterm.js highlighting |

Frontend tests mock the DOM and Tauri IPC calls. Before cutting a release, manually verify dragging files from Windows Explorer as well as uploading, downloading, canceling overwrites, and handling servers without atomic rename support on a real SFTP server.

## Project Structure

| Path | Purpose |
| --- | --- |
| [src/](src/) | HTML, CSS, session logic, Chinese/English i18n strings, and bundled xterm.js assets |
| [lib.rs](src-tauri/src/lib.rs) | Tauri commands, session management, local terminal, port forwarding, and platform integration |
| [ssh.rs](src-tauri/src/ssh.rs) · [extras.rs](src-tauri/src/extras.rs) | SSH handshake and auth, jump chains, SFTP, monitor probes, and JSON backup |
| [db.rs](src-tauri/src/db.rs) · [vault.rs](src-tauri/src/vault.rs) | SQLite schema, migrations, and master password encryption |
| [bastion.rs](src-tauri/src/bastion.rs) · [zmodem.rs](src-tauri/src/zmodem.rs) | Bastion CLI argument parsing and terminal file transfers |
| [updater.rs](src-tauri/src/updater.rs) | Version comparison, release asset matching, and update checks |

## Version Checks & Releases

By default, Termix checks the [latest GitHub Release](https://github.com/Eilens/termix/releases/latest) via system `curl` on startup. Manual checks and toggling auto-check are available under **Settings → About & Updates**. When an update is found, Termix picks a download URL for the current OS and architecture, or opens the Releases page if no matching asset is found. Installation is performed by the user.

All workflows below build both AMD64 and ARM64 targets and run on manual dispatch or when pushing a `v*` tag.

| Workflow | AMD64 | ARM64 | Artifacts |
| --- | --- | --- | --- |
| [Windows](.github/workflows/build-windows.yml) | `x86_64-pc-windows-msvc` | `aarch64-pc-windows-msvc` | `.exe`, `.msi` |
| [macOS](.github/workflows/build-macos.yml) | `x86_64-apple-darwin` | `aarch64-apple-darwin` | `.app`, `.dmg` |
| [Linux](.github/workflows/build-linux.yml) | `x86_64-unknown-linux-gnu` | `aarch64-unknown-linux-gnu` | `.deb`, `.rpm`, `.AppImage` |

1. Bump the version in both [Cargo.toml](src-tauri/Cargo.toml) and [tauri.conf.json](src-tauri/tauri.conf.json), run `cargo check --manifest-path src-tauri/Cargo.toml`, and inspect changes to `Cargo.lock`.
2. Run tests and commit the version bump. Create and push a matching tag (for example, `v0.2.0`).
3. Download and verify artifacts from GitHub Actions. The workflows only upload build artifacts—maintainers must create the GitHub Release separately and attach the installers, keeping architecture markers in filenames so the updater can match them.

## License

[MIT](LICENSE)

> AI-generated
