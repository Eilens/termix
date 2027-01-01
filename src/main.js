const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

/* ===== 自绘窗口控制 ===== */
(async () => {
  const w = window.__TAURI__.window?.getCurrentWindow
    ? window.__TAURI__.window.getCurrentWindow()
    : window.__TAURI__.webviewWindow?.getCurrentWebviewWindow?.() || null;
  if (!w) return;
  document.getElementById('win-min').addEventListener('click', () => w.minimize());
  document.getElementById('win-max').addEventListener('click', async () => {
    const maximized = await w.isMaximized();
    maximized ? w.unmaximize() : w.maximize();
  });
  document.getElementById('win-close').addEventListener('click', async () => {
    if (typeof editorState !== 'undefined' && editorState.open && editorState.dirty) {
      const ok = await showConfirm({
        title: '有未保存的远程文件',
        message: `「${editorState.path}」有未保存的修改，确定放弃修改并关闭 Termix？`,
        confirmText: '放弃并关闭',
      });
      if (!ok) return;
    }
    w.close();
  });

  const topbar = document.getElementById('topbar');
  topbar.addEventListener('mousedown', e => {
    if (e.target.closest('button')) return;
    if (e.button !== 0) return;
    w.startDragging();
  });
  topbar.addEventListener('dblclick', e => {
    if (e.target.closest('button')) return;
    w.isMaximized().then(m => (m ? w.unmaximize() : w.maximize()));
  });
})();

const $ = id => document.getElementById(id);
function setStatus(text) { const el = $('status'); if (el) el.textContent = text; }
function escapeHtml(s) {
  const d = document.createElement('div');
  d.textContent = s == null ? '' : String(s);
  return d.innerHTML;
}
function toBase64(bytes) {
  let bin = '';
  const chunk = 8192;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
  }
  return btoa(bin);
}
function fromBase64(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}
function formatTime(ts) {
  if (!ts) return '-';
  const d = new Date(ts * 1000);
  const p = n => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}
function timeAgo(ts) {
  if (!ts) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (diff < 60) return '刚刚';
  if (diff < 3600) return Math.floor(diff / 60) + ' 分钟前';
  if (diff < 86400) return Math.floor(diff / 3600) + ' 小时前';
  if (diff < 86400 * 7) return Math.floor(diff / 86400) + ' 天前';
  const d = new Date(ts * 1000);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}
function shQuote(s) {
  return "'" + String(s).replace(/'/g, "'\\''") + "'";
}
async function readClipboardText() {
  try {
    return await invoke('clipboard_read_text');
  } catch (e) {
    try { return await navigator.clipboard.readText(); } catch (_) { return ''; }
  }
}
async function writeClipboardText(text) {
  try {
    await invoke('clipboard_write_text', { text: String(text) });
  } catch (e) {
    try { await navigator.clipboard.writeText(String(text)); } catch (_) {}
  }
}

/* ================= Toast ================= */
function showToast(msg, kind = 'error') {
  let el = document.getElementById('toast');
  if (!el) {
    el = document.createElement('div');
    el.id = 'toast';
    document.body.appendChild(el);
  }
  el.textContent = msg;
  el.className = 'toast ' + kind;
  el.hidden = false;
  clearTimeout(el._t);
  el._t = setTimeout(() => { el.hidden = true; }, kind === 'error' ? 5000 : 2800);
}
function showConnError(msg) {
  if (!$('modal-overlay').hidden) showModalError(msg);
  else showToast(msg);
}

/* ================= 通用子弹窗 ================= */
let subModalOnOk = null;
let subModalOnCancel = null;
function openSubModal(title, html, okText, onOk, onCancel = null) {
  $('sub-modal-title').textContent = title;
  $('sub-modal-body').innerHTML = html;
  const okBtn = $('sub-modal-ok');
  if (okText) {
    okBtn.textContent = okText;
    okBtn.style.display = '';
    subModalOnOk = onOk;
  } else {
    okBtn.style.display = 'none';
    subModalOnOk = null;
  }
  subModalOnCancel = onCancel;
  $('sub-modal-overlay').hidden = false;
}
function closeSubModal() {
  $('sub-modal-overlay').hidden = true;
  const onCancel = subModalOnCancel;
  subModalOnOk = null;
  subModalOnCancel = null;
  if (onCancel) onCancel();
}
$('sub-modal-ok').addEventListener('click', async () => {
  if (subModalOnOk) await subModalOnOk();
});
$('sub-modal-cancel').addEventListener('click', closeSubModal);
$('sub-modal-overlay').addEventListener('mousedown', e => {
  if (e.target === $('sub-modal-overlay')) closeSubModal();
});

/* ================= 主题化确认弹窗（替代原生 confirm） ================= */
function showConfirm({ title = '确认操作', message = '', confirmText = '确定', cancelText = '取消', danger = true } = {}) {
  return new Promise(resolve => {
    let overlay = document.getElementById('confirm-overlay');
    if (!overlay) {
      overlay = document.createElement('div');
      overlay.id = 'confirm-overlay';
      overlay.innerHTML =
        '<div id="confirm-card">' +
        '<div class="confirm-head">' +
        '<div id="confirm-icon" class="confirm-icon"></div>' +
        '<h3 id="confirm-title"></h3>' +
        '</div>' +
        '<div id="confirm-msg"></div>' +
        '<div class="confirm-actions">' +
        '<button id="confirm-cancel" class="btn-outline"></button>' +
        '<button id="confirm-ok"></button>' +
        '</div>' +
        '</div>';
      document.body.appendChild(overlay);
    }
    const icon = $('confirm-icon');
    icon.className = 'confirm-icon' + (danger ? '' : ' info');
    icon.innerHTML = danger
      ? '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>'
      : '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="10"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/></svg>';
    $('confirm-title').textContent = title;
    $('confirm-msg').textContent = message;
    const cancelBtn = $('confirm-cancel');
    const okBtn = $('confirm-ok');
    cancelBtn.textContent = cancelText;
    okBtn.textContent = confirmText;
    okBtn.className = danger ? 'btn-danger' : 'btn-primary';
    overlay.hidden = false;
    okBtn.focus();

    const finish = val => {
      overlay.hidden = true;
      document.removeEventListener('keydown', onKey);
      resolve(val);
    };
    const onKey = e => {
      if (e.key === 'Escape') { e.preventDefault(); finish(false); }
      else if (e.key === 'Enter') { e.preventDefault(); finish(true); }
    };
    okBtn.onclick = () => finish(true);
    cancelBtn.onclick = () => finish(false);
    overlay.onmousedown = e => { if (e.target === overlay) finish(false); };
    document.addEventListener('keydown', onKey);
  });
}

/* ================= 全局状态 ================= */
let allHosts = [];
let allGroups = [];
let selectedHostId = null;
let activeGroupFilter = null;
let filterStarredOnly = false;
let hostMeta = {}; // { [hostId]: { starred?: boolean, tag?: string, color?: string } }
let hostSortMode = 'group';
let hostViewMode = 'grid';

// 会话：id -> { name, term, fit, holder, tabEl, meta }
const sessions = new Map();
let activeSessionId = null;
// 多窗格分屏与多工作区状态：支持同时保持多个独立 Workspace，可自由调整比例、临时最大化、保存与恢复
let paneIds = [];
let splitDir = 'row'; // 'row' | 'col'
let workspaceName = 'Workspace';
let colRatio = 0.5;
let rowRatio = 0.5;
let maximizedPaneId = null;
let workspaces = []; // [{ id, name, paneIds, splitDir, colRatio, rowRatio, maximizedId }]
let activeWorkspaceId = null;
let savedWorkspaceTemplates = []; // [{ id, name, splitDir, colRatio, rowRatio, panes }]
let lastWorkspaceSnapshot = null; // { name, splitDir, colRatio, rowRatio, panes, savedAt }
let lastSnapshotDismissed = false;
const closedSessionHistory = []; // max 10, for Ctrl+Shift+T reopen
let workspaceCounter = 0;
let draggingTabId = null;

/* ================= 视图切换 ================= */
const VIEW_MAP = {
  hosts: 'home-view',
  term: 'term-view',
  sftp: 'sftp-view',
  keychain: 'keychain-view',
  forwarding: 'forwarding-view',
  snippets: 'snippets-view',
  known: 'known-view',
  logs: 'logs-view',
  settings: 'settings-view',
};

function switchView(name) {
  Object.entries(VIEW_MAP).forEach(([k, id]) => {
    const el = $(id);
    if (el) el.classList.toggle('active', k === name);
  });
  $('app')?.classList.toggle('in-terminal', name === 'term');
  document.querySelectorAll('#sidenav .nav-item').forEach(n => {
    n.classList.toggle('active', n.dataset.nav === name);
  });
  $('top-tab-vaults').classList.toggle('active', name !== 'sftp' && name !== 'term');
  $('top-tab-sftp').classList.toggle('active', name === 'sftp');
  sessions.forEach((s, sid) => s.tabEl.classList.toggle('active', name === 'term' && sid === activeSessionId));
  if (typeof syncWorkspaceTab === 'function') syncWorkspaceTab();

  if (name === 'hosts') { refreshHosts(); renderWorkspaceTemplatesSection?.(); }
  if (name === 'sftp') prepareSftpHosts();
  else invalidateSftp();
  if (name === 'keychain') refreshKeychain();
  if (name === 'forwarding') refreshPortForwards();
  if (name === 'snippets') refreshSnippets();
  if (name === 'known') refreshKnownHosts();
  if (name === 'logs') refreshLogs();
  if (name === 'settings') renderSettingsView();
  if (name === 'term' && activeSessionId && sessions.has(activeSessionId)) {
    refreshQuickCmdBar();
    syncTermSidebarState();
    syncReconnectBanner();
    applySplitLayout();
    requestAnimationFrame(() => {
      paneIds.forEach(pid => { const ps = sessions.get(pid); if (ps) ps.fit.fit(); });
      sessions.get(activeSessionId)?.term.focus();
    });
  } else if (typeof syncMonitorUI === 'function') {
    syncMonitorUI();
  }
}

document.querySelectorAll('#sidenav .nav-item').forEach(item => {
  item.addEventListener('click', () => switchView(item.dataset.nav));
});
$('top-tab-vaults').addEventListener('click', () => switchView('hosts'));
$('top-tab-sftp').addEventListener('click', () => switchView('sftp'));
$('btn-open-sftp').addEventListener('click', () => switchView('sftp'));
/* ===== 平台自适应（Windows / macOS / Linux） ===== */
let runtimePlatform = {
  os: /Mac/i.test(navigator.platform || navigator.userAgent) ? 'macos' : (/Win/i.test(navigator.platform || navigator.userAgent) ? 'windows' : 'linux'),
  arch: '',
  default_shell: /Mac/i.test(navigator.platform || navigator.userAgent) ? 'zsh' : (/Win/i.test(navigator.platform || navigator.userAgent) ? 'powershell' : 'bash'),
};
const isMac = () => runtimePlatform.os === 'macos';
const isWin = () => runtimePlatform.os === 'windows';
function defaultKeyPathPlaceholder() {
  return isWin() ? 'C:\\Users\\you\\.ssh\\id_ed25519' : '~/.ssh/id_ed25519';
}
function formatShortcutLabel(combo) {
  return isMac() ? String(combo || '').replace(/Ctrl\+/g, '⌘') : String(combo || '');
}
function populateLocalShellOptions() {
  const sel = $('set-local-shell');
  if (!sel) return;
  const opts = isWin()
    ? [
        ['powershell', 'Windows PowerShell 5.1'],
        ['cmd', 'CMD'],
        ['pwsh', 'PowerShell 7 (pwsh)'],
        ['wsl', 'WSL'],
      ]
    : isMac()
      ? [
          ['zsh', 'zsh (macOS 默认)'],
          ['bash', 'bash'],
          ['sh', 'sh'],
          ['pwsh', 'PowerShell 7 (pwsh)'],
        ]
      : [
          ['bash', 'bash (默认)'],
          ['zsh', 'zsh'],
          ['sh', 'sh'],
          ['pwsh', 'PowerShell 7 (pwsh)'],
        ];
  sel.innerHTML = opts.map(([v, label]) => `<option value="${v}">${escapeHtml(label)}</option>`).join('');
  if (!opts.some(([v]) => v === appSettings.localShell)) {
    appSettings.localShell = runtimePlatform.default_shell;
  }
  sel.value = appSettings.localShell;
}
function applyPlatformUI() {
  document.documentElement.dataset.os = runtimePlatform.os;
  populateLocalShellOptions();
  const kp = $('f-keypath');
  if (kp) kp.placeholder = defaultKeyPathPlaceholder();
}

function localShellLabel(mode) {
  return ({
    powershell: 'Local Terminal',
    cmd: 'CMD',
    pwsh: 'PowerShell 7',
    wsl: 'WSL',
    zsh: 'zsh',
    bash: 'bash',
    sh: 'sh',
  })[mode] || 'Local Terminal';
}
$('btn-local-cmd').addEventListener('click', () => {
  const shell = appSettings.localShell || runtimePlatform.default_shell;
  establishConnect(() => invoke('local_cmd_open', { shell }), localShellLabel(shell), { kind: 'local', shell }, { skipOverlay: true });
});

/* ================= 会话终端 ================= */
function stripSessionSuffix(name) {
  return String(name || '').replace(/\s+\(\d+\)$/, '');
}

function nextUniqueSessionName(rawName) {
  const base = String(rawName || '').trim() || 'session';
  const used = new Set();
  sessions.forEach(s => { if (s?.name) used.add(s.name); });
  pendingConnects.forEach(entry => {
    if (entry?.state === 'connecting' && entry.displayName) used.add(entry.displayName);
  });
  const tabsBar = $('session-tabs');
  if (tabsBar && typeof tabsBar.querySelectorAll === 'function') {
    tabsBar.querySelectorAll('.session-tab.connecting .tab-name').forEach(el => {
      const txt = (el.textContent || '').trim();
      if (txt) used.add(txt);
    });
  }
  if (!used.has(base)) return base;
  let idx = 1;
  while (used.has(`${base} (${idx})`)) idx++;
  return `${base} (${idx})`;
}

function renameSession(id, newName) {
  const s = sessions.get(id);
  const trimmed = String(newName || '').trim();
  if (!s || !trimmed) return false;
  s.name = trimmed;
  s.baseName = trimmed;
  s.customName = true;
  const nameEl = s.tabEl?.querySelector?.('.tab-name');
  if (nameEl) nameEl.textContent = trimmed;
  const bn = s.holder?.querySelector?.('.pane-badge-name');
  if (bn) bn.textContent = trimmed;
  if (s.tabEl) s.tabEl.title = `${trimmed}（右键重命名，双击复制会话）`;
  return true;
}

function openRenameSessionModal(id) {
  const s = sessions.get(id);
  if (!s) return;
  openSubModal(
    '重命名会话标签',
    `<label>标签名称<input id="tab-rename-input" type="text" value="${escapeHtml(s.name)}"></label>`,
    '保存',
    () => {
      const newName = $('tab-rename-input').value.trim();
      if (!newName) return;
      renameSession(id, newName);
      closeSubModal();
    }
  );
  setTimeout(() => {
    const inp = $('tab-rename-input');
    inp?.focus();
    inp?.select?.();
  }, 50);
}

function startInlineRenameSession(id) {
  const s = sessions.get(id);
  if (!s) return;
  const tabEl = s.tabEl;
  const nameEl = tabEl?.querySelector?.('.tab-name');
  if (!tabEl || !nameEl || tabEl.classList?.contains?.('in-workspace')) {
    openRenameSessionModal(id);
    return;
  }
  if (tabEl.querySelector?.('.tab-rename-input')) return;

  const original = s.name;
  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'tab-rename-input';
  input.value = original;
  input.size = Math.max(8, Math.min(28, original.length + 2));

  let finished = false;
  const finish = commit => {
    if (finished) return;
    finished = true;
    const next = input.value.trim();
    input.replaceWith(nameEl);
    if (commit && next) renameSession(id, next);
  };

  input.addEventListener('pointerdown', ev => ev.stopPropagation());
  input.addEventListener('mousedown', ev => ev.stopPropagation());
  input.addEventListener('click', ev => ev.stopPropagation());
  input.addEventListener('dblclick', ev => ev.stopPropagation());
  input.addEventListener('keydown', ev => {
    ev.stopPropagation();
    if (ev.key === 'Enter') { ev.preventDefault(); finish(true); }
    else if (ev.key === 'Escape') { ev.preventDefault(); finish(false); }
  });
  input.addEventListener('blur', () => finish(true));

  nameEl.replaceWith(input);
  input.focus();
  input.select();
}

function makeSessionDom(name) {
  const holder = document.createElement('div');
  holder.className = 'term-holder';
  const badge = document.createElement('div');
  badge.className = 'pane-badge';
  badge.title = '拖动调整位置，双击最大化/恢复，拖到顶栏移出分屏；右键更多操作';
  badge.innerHTML =
    '<span class="pane-badge-grip" aria-hidden="true">⋮⋮</span>' +
    '<span class="pane-badge-name"></span>' +
    '<button type="button" class="pane-badge-max" title="临时最大化此窗格（双击徽标也可切换）">⤢</button>' +
    '<button type="button" class="pane-badge-close" title="移出分屏（保持在线，恢复独立标签）">×</button>';
  badge.querySelector('.pane-badge-name').textContent = name;
  holder.appendChild(badge);
  const inner = document.createElement('div');
  inner.style.cssText = 'width:100%;height:100%';
  holder.appendChild(inner);
  $('term-stack').appendChild(holder);

  const term = new Terminal({
    cursorBlink: appSettings.cursorBlink,
    cursorStyle: appSettings.cursorStyle,
    fontSize: appSettings.fontSize,
    fontFamily: appSettings.fontFamily,
    scrollback: appSettings.scrollback,
    theme: getEffectiveTermTheme(),
    allowProposedApi: true,
  });
  term.open(inner);
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  fit.fit();
  // 右键复制/粘贴（对标 Termix / Xshell；走后端原生剪贴板，免 WebView2 权限弹窗）
  inner.addEventListener('mouseup', () => {
    if (!appSettings.autoCopySelect) return;
    const sel = term.getSelection();
    if (sel) writeClipboardText(sel);
  });
  inner.addEventListener('contextmenu', async e => {
    e.preventDefault();
    const sel = term.getSelection();
    if (sel && !appSettings.autoCopySelect) {
      await writeClipboardText(sel);
      term.clearSelection();
      showToast('已复制选中文本', 'info');
    } else {
      const source = activeSessionId;
      const text = await readClipboardText();
      if (text && source === activeSessionId && sessions.get(source)?.term === term) {
        await pasteTextToTerminal(source, text);
      }
    }
  });
  // Ctrl/Cmd + 滚轮快捷缩放终端字体大小
  inner.addEventListener('wheel', e => {
    if (!(e.ctrlKey || e.metaKey) || e.deltaY === 0) return;
    e.preventDefault();
    e.stopPropagation();
    adjustFontSize(e.deltaY < 0 ? 1 : -1);
  }, { passive: false });

  const tabEl = document.createElement('button');
  tabEl.className = 'session-tab';
  tabEl.title = `${name}（右键重命名，双击复制会话）`;
  tabEl.innerHTML = '<span class="dot"></span><span class="tab-name"></span><span class="tab-close" title="断开">×</span>';
  tabEl.querySelector('.tab-name').textContent = name;
  $('session-tabs').appendChild(tabEl);
  return { holder, term, fit, tabEl };
}

function clampSplitRatio(r) {
  const n = Number(r);
  if (!Number.isFinite(n)) return 0.5;
  return Math.max(0.18, Math.min(0.82, Math.round(n * 1000) / 1000));
}

function genWorkspaceId() {
  workspaceCounter += 1;
  return `ws-${Date.now()}-${workspaceCounter}`;
}

function nextWorkspaceName(base = 'Workspace') {
  const used = new Set(workspaces.map(w => w.name));
  if (!used.has(base)) return base;
  let i = 2;
  while (used.has(`${base} ${i}`)) i++;
  return `${base} ${i}`;
}

function getActiveWorkspace() {
  if (!activeWorkspaceId) return null;
  return workspaces.find(w => w.id === activeWorkspaceId) || null;
}

function findWorkspaceBySession(sid) {
  return workspaces.find(w => w.paneIds.includes(sid)) || null;
}

function sessionInAnyWorkspace(sid) {
  return workspaces.some(w => w.paneIds.includes(sid)) || (paneIds.length > 1 && paneIds.includes(sid));
}

function saveCurrentWsToMemory() {
  const ws = getActiveWorkspace();
  if (!ws || paneIds.length <= 1) return;
  ws.name = workspaceName;
  ws.paneIds = [...paneIds];
  ws.splitDir = splitDir;
  ws.colRatio = clampSplitRatio(colRatio);
  ws.rowRatio = clampSplitRatio(rowRatio);
  ws.maximizedId = (maximizedPaneId && paneIds.includes(maximizedPaneId)) ? maximizedPaneId : null;
}

function pruneWorkspaces() {
  for (let i = workspaces.length - 1; i >= 0; i--) {
    const w = workspaces[i];
    w.paneIds = w.paneIds.filter(pid => sessions.has(pid));
    if (w.maximizedId && !w.paneIds.includes(w.maximizedId)) w.maximizedId = null;
    if (w.paneIds.length <= 1) {
      if (w.id === activeWorkspaceId) activeWorkspaceId = null;
      workspaces.splice(i, 1);
    }
  }
}

function syncActiveWorkspaceRecord() {
  pruneWorkspaces();
  paneIds = paneIds.filter(pid => sessions.has(pid));
  if (maximizedPaneId && (!paneIds.includes(maximizedPaneId) || paneIds.length <= 1)) {
    maximizedPaneId = null;
  }
  if (paneIds.length > 1) {
    // 一个会话最多属于一个工作区，若被拖入当前工作区则从旧工作区移出
    workspaces.forEach(w => {
      if (w.id !== activeWorkspaceId) {
        w.paneIds = w.paneIds.filter(pid => !paneIds.includes(pid));
      }
    });
    pruneWorkspaces();
    let ws = getActiveWorkspace();
    if (!ws) {
      const name = (workspaceName && workspaceName !== 'Workspace')
        ? workspaceName
        : nextWorkspaceName('Workspace');
      ws = {
        id: genWorkspaceId(),
        name,
        paneIds: [...paneIds],
        splitDir,
        colRatio: clampSplitRatio(colRatio),
        rowRatio: clampSplitRatio(rowRatio),
        maximizedId: maximizedPaneId,
      };
      workspaces.push(ws);
      activeWorkspaceId = ws.id;
      workspaceName = ws.name;
    } else {
      ws.name = workspaceName;
      ws.paneIds = [...paneIds];
      ws.splitDir = splitDir;
      ws.colRatio = clampSplitRatio(colRatio);
      ws.rowRatio = clampSplitRatio(rowRatio);
      ws.maximizedId = maximizedPaneId;
    }
    persistLastWorkspaceSnapshot();
  } else if (activeWorkspaceId) {
    const ws = getActiveWorkspace();
    if (ws && ws.paneIds.length <= 1) {
      const idx = workspaces.findIndex(w => w.id === activeWorkspaceId);
      if (idx !== -1) workspaces.splice(idx, 1);
      activeWorkspaceId = null;
      maximizedPaneId = null;
    }
  }
}

function activateWorkspace(wsId, focusSessionId = null) {
  const target = workspaces.find(w => w.id === wsId);
  if (!target) return false;
  if (activeWorkspaceId && activeWorkspaceId !== wsId) {
    saveCurrentWsToMemory();
  }
  target.paneIds = target.paneIds.filter(pid => sessions.has(pid));
  if (target.paneIds.length === 0) {
    pruneWorkspaces();
    return false;
  }
  const ov = $('conn-overlay');
  if (ov && !ov.hidden) {
    ov.hidden = true;
    stopConnTimer();
    clearTimeout(connState.fadeTimer);
    connState.activeId = null;
  }
  pendingConnects.forEach(entry => entry.tabEl?.classList?.remove?.('active'));
  if (target.paneIds.length === 1) {
    const only = target.paneIds[0];
    const idx = workspaces.findIndex(w => w.id === wsId);
    if (idx !== -1) workspaces.splice(idx, 1);
    activeWorkspaceId = null;
    paneIds = [only];
    activeSessionId = only;
    maximizedPaneId = null;
    colRatio = 0.5;
    rowRatio = 0.5;
    switchView('term');
    return true;
  }
  activeWorkspaceId = target.id;
  workspaceName = target.name;
  paneIds = [...target.paneIds];
  splitDir = target.splitDir || 'row';
  colRatio = clampSplitRatio(target.colRatio ?? 0.5);
  rowRatio = clampSplitRatio(target.rowRatio ?? 0.5);
  maximizedPaneId = (target.maximizedId && paneIds.includes(target.maximizedId)) ? target.maximizedId : null;
  activeSessionId = (focusSessionId && paneIds.includes(focusSessionId)) ? focusSessionId : paneIds[0];
  switchView('term');
  return true;
}

function toggleMaximizePane(sid) {
  if (paneIds.length <= 1 || !paneIds.includes(sid)) return false;
  maximizedPaneId = maximizedPaneId === sid ? null : sid;
  activeSessionId = sid;
  applySplitLayout();
  requestAnimationFrame(() => {
    if (maximizedPaneId) {
      sessions.get(maximizedPaneId)?.fit.fit();
      sessions.get(maximizedPaneId)?.term.focus();
    } else {
      paneIds.forEach(pid => sessions.get(pid)?.fit.fit());
      sessions.get(sid)?.term.focus();
    }
  });
  return maximizedPaneId === sid;
}

function resetSplitRatios() {
  colRatio = 0.5;
  rowRatio = 0.5;
  applySplitLayout();
  requestAnimationFrame(() => {
    paneIds.forEach(pid => sessions.get(pid)?.fit.fit());
  });
}

function serializeWorkspacePanes(ids) {
  const panes = [];
  for (const sid of ids) {
    const s = sessions.get(sid);
    if (!s || !s.meta) continue;
    if (s.meta.kind === 'saved' && s.meta.host?.id != null) {
      panes.push({ kind: 'saved', hostId: s.meta.host.id, label: s.name });
    } else if (s.meta.kind === 'local') {
      panes.push({ kind: 'local', shell: s.meta.shell || appSettings.localShell || runtimePlatform.default_shell, label: s.name });
    }
  }
  return panes;
}

function persistLastWorkspaceSnapshot() {
  const ws = getActiveWorkspace() || (workspaces.length ? workspaces[workspaces.length - 1] : null);
  if (!ws || ws.paneIds.length <= 1) return;
  const panes = serializeWorkspacePanes(ws.paneIds);
  if (panes.length < 2) return;
  lastWorkspaceSnapshot = {
    name: ws.name,
    splitDir: ws.splitDir || 'row',
    colRatio: clampSplitRatio(ws.colRatio ?? 0.5),
    rowRatio: clampSplitRatio(ws.rowRatio ?? 0.5),
    panes,
    savedAt: Math.floor(Date.now() / 1000),
  };
  saveSetting('lastWorkspaceSnapshot', lastWorkspaceSnapshot);
}

function saveWorkspaceTemplate(name) {
  const target = getActiveWorkspace();
  const ids = target ? target.paneIds : paneIds;
  if (ids.length <= 1) {
    showToast('至少需要 2 个分屏窗格才能保存工作区', 'info');
    return null;
  }
  const panes = serializeWorkspacePanes(ids);
  if (panes.length < 2) {
    showToast('仅支持保存已保存主机和本地终端（不保存临时密码）', 'info');
    return null;
  }
  const trimmed = String(name || workspaceName || 'Workspace').trim() || 'Workspace';
  const existing = savedWorkspaceTemplates.find(t => t.name === trimmed);
  const tpl = {
    id: existing ? existing.id : `wtpl-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    name: trimmed,
    splitDir: target?.splitDir || splitDir || 'row',
    colRatio: clampSplitRatio(target?.colRatio ?? colRatio),
    rowRatio: clampSplitRatio(target?.rowRatio ?? rowRatio),
    panes,
    updatedAt: Math.floor(Date.now() / 1000),
  };
  if (existing) {
    Object.assign(existing, tpl);
  } else {
    savedWorkspaceTemplates.push(tpl);
  }
  saveSetting('workspaceTemplates', savedWorkspaceTemplates);
  renderWorkspaceTemplatesSection();
  showToast(`已保存工作区模板「${trimmed}」（${panes.length} 窗格）`, 'info');
  return tpl;
}

function openSaveWorkspaceModal(wsId = null) {
  const target = wsId ? workspaces.find(w => w.id === wsId) : getActiveWorkspace();
  const defaultName = target?.name || workspaceName || 'Workspace';
  openSubModal(
    '保存工作区布局',
    `<div style="font-size:12px;color:var(--text-muted);margin-bottom:10px">仅保存主机引用、本地终端和分屏比例，不会明文存储密码。</div>` +
    `<label>工作区名称<input id="ws-tpl-name-input" type="text" value="${escapeHtml(defaultName)}"></label>`,
    '保存模板',
    () => {
      const v = $('ws-tpl-name-input').value.trim();
      if (!v) return;
      if (target) {
        target.name = v;
        if (target.id === activeWorkspaceId) workspaceName = v;
      }
      saveWorkspaceTemplate(v);
      syncWorkspaceTab();
      closeSubModal();
    }
  );
  setTimeout(() => {
    const inp = $('ws-tpl-name-input');
    inp?.focus();
    inp?.select?.();
  }, 50);
}

function deleteWorkspaceTemplate(tplId) {
  savedWorkspaceTemplates = savedWorkspaceTemplates.filter(t => t.id !== tplId);
  saveSetting('workspaceTemplates', savedWorkspaceTemplates);
  renderWorkspaceTemplatesSection();
}

async function launchWorkspaceTemplate(tpl) {
  if (!tpl || !Array.isArray(tpl.panes) || !tpl.panes.length) return null;
  const hasSaved = tpl.panes.some(p => p.kind === 'saved');
  if (hasSaved && vaultState.enabled && !vaultState.unlocked) {
    openVaultUnlockModal({ onSuccess: () => launchWorkspaceTemplate(tpl) });
    return null;
  }
  showToast(`正在打开工作区「${tpl.name}」(${tpl.panes.length} 窗格)…`, 'info');
  // 同一 hostId 串行连接（避免触发 connectingHosts 防重锁），不同主机并发连接
  const results = new Array(tpl.panes.length).fill(null);
  const hostQueues = new Map();
  await Promise.all(tpl.panes.map((p, idx) => {
    const run = async () => {
      if (p.kind === 'local') {
        const shell = p.shell || appSettings.localShell || runtimePlatform.default_shell;
        results[idx] = await establishConnect(
          () => invoke('local_cmd_open', { shell }),
          p.label || localShellLabel(shell),
          { kind: 'local', shell },
          { skipOverlay: true, preserveSplit: true }
        );
        return;
      }
      if (p.kind === 'saved' && p.hostId != null) {
        let host = getLatestHost(p.hostId);
        if (!host) {
          try {
            const hosts = await invoke('host_list');
            if (Array.isArray(hosts)) {
              allHosts = hosts;
              host = getLatestHost(p.hostId);
            }
          } catch (e) {}
        }
        if (!host) return;
        results[idx] = await connectSavedHost(host, { preserveSplit: true, skipOverlay: true });
      }
    };
    if (p.kind === 'saved' && p.hostId != null) {
      const prev = hostQueues.get(p.hostId) || Promise.resolve();
      const next = prev.then(run, run);
      hostQueues.set(p.hostId, next);
      return next;
    }
    return run();
  }));
  const openedIds = results.filter(id => id && sessions.has(id));
  if (!openedIds.length) {
    showToast(`工作区「${tpl.name}」没有成功连接任何窗格`, 'error');
    return null;
  }
  if (openedIds.length < tpl.panes.length) {
    showToast(`已连接 ${openedIds.length}/${tpl.panes.length} 个窗格（部分主机不可用或已删除）`, 'info');
  }
  if (openedIds.length === 1) {
    activateSession(openedIds[0]);
    return openedIds[0];
  }
  if (activeWorkspaceId) saveCurrentWsToMemory();
  const ws = {
    id: genWorkspaceId(),
    name: nextWorkspaceName(tpl.name || 'Workspace'),
    paneIds: openedIds,
    splitDir: tpl.splitDir === 'col' ? 'col' : 'row',
    colRatio: clampSplitRatio(tpl.colRatio ?? 0.5),
    rowRatio: clampSplitRatio(tpl.rowRatio ?? 0.5),
    maximizedId: null,
  };
  workspaces.push(ws);
  activateWorkspace(ws.id, openedIds[0]);
  return ws.id;
}

function renderWorkspaceTemplatesSection() {
  const restoreBanner = $('ws-restore-banner');
  if (restoreBanner) {
    const showRestore = !!(lastWorkspaceSnapshot && !lastSnapshotDismissed && Array.isArray(lastWorkspaceSnapshot.panes) && lastWorkspaceSnapshot.panes.length >= 2 && workspaces.length === 0);
    restoreBanner.hidden = !showRestore;
    if (showRestore && $('ws-restore-text')) {
      $('ws-restore-text').textContent = `上次工作区：「${lastWorkspaceSnapshot.name}」（${lastWorkspaceSnapshot.panes.length} 个窗格 · ${lastWorkspaceSnapshot.splitDir === 'col' ? '上下' : '左右'}分屏）`;
    }
  }
  const wrap = $('ws-templates-wrap');
  const grid = $('ws-templates-grid');
  const meta = $('ws-tpl-meta');
  if (!wrap || !grid) return;
  wrap.hidden = savedWorkspaceTemplates.length === 0;
  if (meta) meta.textContent = savedWorkspaceTemplates.length ? `· ${savedWorkspaceTemplates.length}` : '';
  grid.innerHTML = '';
  savedWorkspaceTemplates.forEach(tpl => {
    const card = document.createElement('div');
    card.className = 'ws-tpl-card';
    card.setAttribute?.('role', 'button');
    card.tabIndex = 0;
    const summary = tpl.panes.map(p => p.label || (p.kind === 'local' ? 'Local' : `Host #${p.hostId}`)).slice(0, 3).join(', ');
    card.innerHTML =
      `<div class="ws-tpl-icon"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg></div>` +
      `<div class="ws-tpl-meta"><div class="ws-tpl-name">${escapeHtml(tpl.name)}</div><div class="ws-tpl-sub">${tpl.panes.length} 窗格 · ${escapeHtml(summary)}</div></div>` +
      `<button type="button" class="ws-tpl-del" title="删除模板">×</button>`;
    card.addEventListener('click', e => {
      if (e.target.closest?.('.ws-tpl-del')) {
        e.stopPropagation();
        deleteWorkspaceTemplate(tpl.id);
        return;
      }
      launchWorkspaceTemplate(tpl);
    });
    card.addEventListener('keydown', e => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        launchWorkspaceTemplate(tpl);
      }
    });
    grid.appendChild(card);
  });
}

function showWorkspaceTemplatesMenu(anchorEl) {
  let menu = document.getElementById('host-ctx-menu');
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'host-ctx-menu';
    document.body.appendChild(menu);
  }
  const items = [];
  if (paneIds.length > 1) {
    items.push({
      label: `保存当前「${workspaceName}」为模板`,
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><polyline points="17 21 17 13 7 13 7 21"/><polyline points="7 3 7 8 15 8"/></svg>',
      action: () => openSaveWorkspaceModal(activeWorkspaceId),
    });
  }
  if (workspaces.length > 1) {
    items.push({ sep: true });
    workspaces.forEach(w => {
      items.push({
        label: `切换到：${w.name} (${w.paneIds.length})${w.id === activeWorkspaceId ? ' ✓' : ''}`,
        icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg>',
        action: () => activateWorkspace(w.id),
      });
    });
  }
  if (savedWorkspaceTemplates.length) {
    items.push({ sep: true });
    savedWorkspaceTemplates.forEach(tpl => {
      items.push({
        label: `启动模板：${tpl.name} (${tpl.panes.length})`,
        icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="5 3 19 12 5 21 5 3"/></svg>',
        action: () => launchWorkspaceTemplate(tpl),
      });
    });
  } else if (items.length <= 1) {
    items.push({
      label: '暂无已保存的工作区模板',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="10"/></svg>',
      action: () => {},
    });
  }
  menu.innerHTML = '';
  items.forEach(it => {
    if (it.sep) {
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      menu.appendChild(sep);
      return;
    }
    const b = document.createElement('button');
    b.className = 'ctx-item';
    b.innerHTML = `<span class="ctx-icon">${it.icon}</span><span>${escapeHtml(it.label)}</span>`;
    b.addEventListener('click', ev => { ev.stopPropagation(); hideHostCtxMenu(); it.action(); });
    menu.appendChild(b);
  });
  menu.hidden = false;
  const aRect = anchorEl.getBoundingClientRect();
  const mRect = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(aRect.right - mRect.width, window.innerWidth - mRect.width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(aRect.bottom + 4, window.innerHeight - mRect.height - 8))}px`;
}

function ensureSplitResizers() {
  const stack = $('term-stack');
  if (!stack || typeof stack.querySelector !== 'function') return { v: null, h: null };
  let v = stack.querySelector('.split-resizer.vertical');
  let h = stack.querySelector('.split-resizer.horizontal');
  if (v && h && v.dataset?.wired) return { v, h };

  const makeResizer = axis => {
    const el = document.createElement('div');
    el.className = `split-resizer ${axis}`;
    el.hidden = true;
    el.title = axis === 'vertical' ? '拖动调整左右比例（双击等分）' : '拖动调整上下比例（双击等分）';
    if (el.dataset) el.dataset.wired = '1';
    el.addEventListener('dblclick', e => {
      e.preventDefault();
      e.stopPropagation();
      if (axis === 'vertical') colRatio = 0.5;
      else rowRatio = 0.5;
      applySplitLayout();
      requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
    });
    el.addEventListener('pointerdown', e => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const rect = stack.getBoundingClientRect();
      if (!rect || rect.width <= 0 || rect.height <= 0) return;
      const pointerId = e.pointerId;
      el.classList.add('dragging');
      stack.classList.add('is-resizing');
      try { if (pointerId != null) el.setPointerCapture?.(pointerId); } catch (_) {}
      let rafPending = false;
      const onMove = mv => {
        if (pointerId != null && mv.pointerId != null && mv.pointerId !== pointerId) return;
        if (axis === 'vertical') {
          colRatio = clampSplitRatio((mv.clientX - rect.left) / rect.width);
        } else {
          rowRatio = clampSplitRatio((mv.clientY - rect.top) / rect.height);
        }
        applySplitGridStyles(stack);
        saveCurrentWsToMemory();
        if (!rafPending) {
          rafPending = true;
          requestAnimationFrame(() => {
            rafPending = false;
            paneIds.forEach(pid => sessions.get(pid)?.fit.fit());
          });
        }
      };
      const onEnd = mv => {
        if (pointerId != null && mv?.pointerId != null && mv.pointerId !== pointerId) return;
        document.removeEventListener('pointermove', onMove, true);
        document.removeEventListener('pointerup', onEnd, true);
        document.removeEventListener('pointercancel', onEnd, true);
        try { if (pointerId != null && el.hasPointerCapture?.(pointerId)) el.releasePointerCapture(pointerId); } catch (_) {}
        el.classList.remove('dragging');
        stack.classList.remove('is-resizing');
        persistLastWorkspaceSnapshot();
        requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
      };
      document.addEventListener('pointermove', onMove, true);
      document.addEventListener('pointerup', onEnd, true);
      document.addEventListener('pointercancel', onEnd, true);
    });
    stack.appendChild(el);
    return el;
  };
  if (!v || !v.addEventListener) v = makeResizer('vertical');
  if (!h || !h.addEventListener) h = makeResizer('horizontal');
  return { v, h };
}

function applySplitGridStyles(stack) {
  if (!stack || !stack.style) return;
  const isMax = !!(maximizedPaneId && paneIds.includes(maximizedPaneId) && paneIds.length > 1);
  const c = clampSplitRatio(colRatio);
  const r = clampSplitRatio(rowRatio);
  const hasCols = !isMax && (paneIds.length === 2 ? splitDir !== 'col' : paneIds.length >= 3);
  const hasRows = !isMax && (paneIds.length === 2 ? splitDir === 'col' : paneIds.length >= 3);

  const c2 = Number((1 - c).toFixed(3));
  const r2 = Number((1 - r).toFixed(3));
  stack.style.gridTemplateColumns = hasCols ? `minmax(120px, ${c}fr) minmax(120px, ${c2}fr)` : '';
  stack.style.gridTemplateRows = hasRows ? `minmax(80px, ${r}fr) minmax(80px, ${r2}fr)` : '';

  const { v, h } = ensureSplitResizers();
  if (v) {
    v.hidden = !hasCols;
    if (hasCols && v.style) v.style.left = `${(c * 100).toFixed(2)}%`;
  }
  if (h) {
    h.hidden = !hasRows;
    if (hasRows && h.style) h.style.top = `${(r * 100).toFixed(2)}%`;
  }
}

function syncWorkspaceTab() {
  const tabsBar = $('session-tabs');
  const inTerm = $('term-view').classList.contains('active');
  const isActiveWs = paneIds.length > 1;
  const list = workspaces.length ? workspaces : [];

  // 清除旧的 workspace-tab 节点，按 workspaces 顺序重建，确保多工作区切换与测试兼容
  if (tabsBar && typeof tabsBar.querySelectorAll === 'function') {
    tabsBar.querySelectorAll('.workspace-tab').forEach(el => el.remove?.());
  }
  if (!list.length) {
    const oldSingle = document.getElementById('workspace-tab');
    if (oldSingle) oldSingle.remove();
    const wsBar = $('ws-bar');
    if (wsBar) wsBar.hidden = true;
    sessions.forEach(s => s.tabEl.classList.remove('in-workspace'));
    return;
  }

  if (tabsBar && typeof tabsBar.insertBefore === 'function') {
    const anchor = tabsBar.firstChild || null;
    list.forEach((ws, idx) => {
      const btn = document.createElement('button');
      const isCur = ws.id === activeWorkspaceId;
      if (isCur || (!activeWorkspaceId && idx === 0)) btn.id = 'workspace-tab';
      const hasUnread = ws.paneIds.some(pid => sessions.get(pid)?.hasUnread);
      btn.className = 'workspace-tab' + (inTerm && isCur ? ' active' : '') + (hasUnread && !(inTerm && isCur) ? ' has-unread' : '');
      if (btn.dataset) btn.dataset.wsId = ws.id;
      btn.title = `${ws.name}（${ws.paneIds.length} 窗格，右键管理）`;
      btn.innerHTML =
        '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg>' +
        `<span class="ws-tab-label">${escapeHtml(ws.name)} (${ws.paneIds.length})</span>` +
        '<span class="tab-close" title="取消分屏（不断开连接）">×</span>';
      btn.addEventListener('click', e => {
        if (e.target.closest?.('.tab-close')) {
          e.stopPropagation();
          exitSplit(null, ws.id);
        } else {
          activateWorkspace(ws.id);
        }
      });
      btn.addEventListener('contextmenu', e => showWorkspaceMenu(e, ws.id));
      tabsBar.insertBefore(btn, anchor);
    });
  } else {
    const wsTab = document.getElementById('workspace-tab');
    const labelEl = document.getElementById('ws-tab-label');
    if (labelEl) labelEl.textContent = `${workspaceName} (${paneIds.length})`;
    if (wsTab) wsTab.classList.toggle('active', inTerm && isActiveWs);
  }

  const wsBar = $('ws-bar');
  if (wsBar) {
    wsBar.hidden = !(inTerm && isActiveWs);
    const t = $('ws-bar-title');
    if (t) t.textContent = workspaceName;
    const c = $('ws-bar-count');
    if (c) c.textContent = `${paneIds.length} panes`;
    const restoreBtn = $('ws-restore-max');
    if (restoreBtn) restoreBtn.hidden = !(maximizedPaneId && paneIds.includes(maximizedPaneId));
    $('ws-layout-row')?.classList.toggle('active', (paneIds.length === 2 || paneIds.length === 3) && splitDir === 'row');
    $('ws-layout-col')?.classList.toggle('active', (paneIds.length === 2 || paneIds.length === 3) && splitDir === 'col');
  }

  // 将已加入任意 Workspace 的独立标签收拢进对应的 Workspace 标签
  sessions.forEach((s, sid) => {
    s.tabEl.classList.toggle('in-workspace', sessionInAnyWorkspace(sid));
  });
}

function showWorkspaceMenu(e, wsId = null) {
  e.preventDefault();
  e.stopPropagation();
  const target = (wsId && workspaces.find(w => w.id === wsId)) || getActiveWorkspace();
  const targetName = target?.name || workspaceName;
  let menu = document.getElementById('host-ctx-menu');
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'host-ctx-menu';
    document.body.appendChild(menu);
  }
  const items = [
    {
      label: '重命名 Workspace',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>',
      action: () => {
        openSubModal(
          '重命名 Workspace',
          `<label>名称<input id="ws-rename-input" type="text" value="${escapeHtml(targetName)}"></label>`,
          '保存',
          () => {
            const v = $('ws-rename-input').value.trim();
            if (!v) return;
            if (target) target.name = v;
            if (!target || target.id === activeWorkspaceId) workspaceName = v;
            syncWorkspaceTab();
            persistLastWorkspaceSnapshot();
            closeSubModal();
          }
        );
        setTimeout(() => $('ws-rename-input')?.focus(), 50);
      },
    },
    {
      label: '保存为工作区模板',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><polyline points="17 21 17 13 7 13 7 21"/></svg>',
      action: () => openSaveWorkspaceModal(target?.id || activeWorkspaceId),
    },
    {
      label: '左右分屏 (Left / Right)',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/></svg>',
      action: () => {
        if (target && target.id !== activeWorkspaceId) activateWorkspace(target.id);
        splitDir = 'row';
        maximizedPaneId = null;
        applySplitLayout();
      },
    },
    {
      label: '上下分屏 (Top / Bottom)',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="12" x2="21" y2="12"/></svg>',
      action: () => {
        if (target && target.id !== activeWorkspaceId) activateWorkspace(target.id);
        splitDir = 'col';
        maximizedPaneId = null;
        applySplitLayout();
      },
    },
    {
      label: '重置为均等比例',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><line x1="12" y1="3" x2="12" y2="21"/><line x1="3" y1="12" x2="21" y2="12"/></svg>',
      action: () => {
        if (target && target.id !== activeWorkspaceId) activateWorkspace(target.id);
        resetSplitRatios();
      },
    },
    {
      label: '取消分屏（恢复独立标签）',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/></svg>',
      action: () => exitSplit(null, target?.id || null),
    },
    { sep: true },
    {
      label: '关闭 Workspace 全部连接',
      danger: true,
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>',
      action: async () => {
        const toClose = target ? [...target.paneIds] : [...paneIds];
        for (const sid of toClose) await closeSession(sid);
      },
    },
  ];
  menu.innerHTML = '';
  items.forEach(it => {
    if (it.sep) {
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      menu.appendChild(sep);
      return;
    }
    const b = document.createElement('button');
    b.className = 'ctx-item' + (it.danger ? ' danger' : '');
    b.innerHTML = `<span class="ctx-icon">${it.icon}</span><span>${escapeHtml(it.label)}</span>`;
    b.addEventListener('click', ev => { ev.stopPropagation(); hideHostCtxMenu(); it.action(); });
    menu.appendChild(b);
  });
  menu.hidden = false;
  const rect = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(e.clientX, window.innerWidth - rect.width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(e.clientY, window.innerHeight - rect.height - 8))}px`;
}

function detachFromSplit(sid) {
  if (paneIds.length <= 1 || !paneIds.includes(sid)) return false;
  const name = sessions.get(sid)?.name || sid;
  paneIds = paneIds.filter(pid => pid !== sid);
  if (maximizedPaneId === sid) maximizedPaneId = null;
  if (activeSessionId === sid) {
    activeSessionId = paneIds[0] || null;
  }
  if (paneIds.length <= 1 && activeWorkspaceId) {
    const idx = workspaces.findIndex(w => w.id === activeWorkspaceId);
    if (idx !== -1) workspaces.splice(idx, 1);
    activeWorkspaceId = null;
    colRatio = 0.5;
    rowRatio = 0.5;
    maximizedPaneId = null;
  }
  applySplitLayout();
  requestAnimationFrame(() => {
    paneIds.forEach(pid => sessions.get(pid)?.fit.fit());
    if (activeSessionId) sessions.get(activeSessionId)?.term.focus();
  });
  showToast(`已将「${name}」移出分屏（连接保持在线）`, 'info');
  return true;
}

function exitSplit(keepId = null, wsId = null) {
  const targetWsId = wsId || activeWorkspaceId;
  const removingActive = !wsId || wsId === activeWorkspaceId;
  if (targetWsId) {
    const idx = workspaces.findIndex(w => w.id === targetWsId);
    if (idx !== -1) workspaces.splice(idx, 1);
  }
  if (!removingActive) {
    syncWorkspaceTab();
    showToast('已取消分屏（连接保持在线）', 'info');
    return;
  }
  const keep = (keepId && sessions.has(keepId))
    ? keepId
    : (activeSessionId && sessions.has(activeSessionId) ? activeSessionId : paneIds.find(pid => sessions.has(pid)));
  activeWorkspaceId = null;
  maximizedPaneId = null;
  colRatio = 0.5;
  rowRatio = 0.5;
  paneIds = keep ? [keep] : [];
  activeSessionId = keep || null;
  applySplitLayout();
  if (keep) {
    requestAnimationFrame(() => sessions.get(keep)?.term.focus());
  }
  showToast('已取消分屏（连接保持在线）', 'info');
}

$('ws-bar-title')?.addEventListener('dblclick', () => {
  const target = getActiveWorkspace();
  if (!target) return;
  openSubModal(
    '重命名 Workspace',
    `<label>名称<input id="ws-rename-input" type="text" value="${escapeHtml(target.name)}"></label>`,
    '保存',
    () => {
      const v = $('ws-rename-input').value.trim();
      if (!v) return;
      target.name = v;
      workspaceName = v;
      syncWorkspaceTab();
      persistLastWorkspaceSnapshot();
      closeSubModal();
    }
  );
  setTimeout(() => $('ws-rename-input')?.focus(), 50);
});
$('ws-layout-row')?.addEventListener('click', () => { splitDir = 'row'; maximizedPaneId = null; applySplitLayout(); });
$('ws-layout-col')?.addEventListener('click', () => { splitDir = 'col'; maximizedPaneId = null; applySplitLayout(); });
$('ws-reset-ratio')?.addEventListener('click', () => resetSplitRatios());
$('ws-save-tpl')?.addEventListener('click', () => openSaveWorkspaceModal(activeWorkspaceId));
$('ws-tpl-menu')?.addEventListener('click', e => {
  e.stopPropagation();
  showWorkspaceTemplatesMenu(e.currentTarget);
});
$('ws-restore-max')?.addEventListener('click', () => {
  if (maximizedPaneId) toggleMaximizePane(maximizedPaneId);
});
$('ws-ungroup')?.addEventListener('click', () => exitSplit());
$('btn-ws-restore-last')?.addEventListener('click', () => {
  if (!lastWorkspaceSnapshot) return;
  lastSnapshotDismissed = true;
  launchWorkspaceTemplate(lastWorkspaceSnapshot);
  renderWorkspaceTemplatesSection();
});
$('btn-ws-dismiss-last')?.addEventListener('click', () => {
  lastSnapshotDismissed = true;
  lastWorkspaceSnapshot = null;
  saveSetting('lastWorkspaceSnapshot', '');
  renderWorkspaceTemplatesSection();
});

function applySplitLayout() {
  syncActiveWorkspaceRecord();
  paneIds = paneIds.filter(pid => sessions.has(pid));
  if (!paneIds.length && activeSessionId && sessions.has(activeSessionId)) {
    paneIds = [activeSessionId];
  }
  const isMax = !!(maximizedPaneId && paneIds.includes(maximizedPaneId) && paneIds.length > 1);
  const stack = $('term-stack');
  stack.classList.remove('layout-single', 'layout-row', 'layout-col', 'layout-grid', 'layout-grid-3', 'has-maximized');
  if (paneIds.length <= 1) stack.classList.add('layout-single');
  else if (paneIds.length === 2) stack.classList.add(splitDir === 'col' ? 'layout-col' : 'layout-row');
  else if (paneIds.length === 3) stack.classList.add('layout-grid-3');
  else stack.classList.add('layout-grid');
  if (isMax) stack.classList.add('has-maximized');

  // 按 paneIds 顺序排列 DOM，保证左右/上下顺序与拖拽位置一致
  const inTerm = $('term-view').classList.contains('active');
  paneIds.forEach(pid => {
    const s = sessions.get(pid);
    if (s) stack.appendChild(s.holder);
  });

  const CELL_CLASSES = ['cell-c1r1', 'cell-c2r1', 'cell-c1r2', 'cell-right-full', 'cell-bottom-full'];
  sessions.forEach((s, sid) => {
    const idx = paneIds.indexOf(sid);
    const vis = idx !== -1;
    s.holder.classList.remove(...CELL_CLASSES);
    if (vis && paneIds.length === 3) {
      if (splitDir === 'col') {
        s.holder.classList.add(idx === 0 ? 'cell-c1r1' : idx === 1 ? 'cell-c2r1' : 'cell-bottom-full');
      } else {
        s.holder.classList.add(idx === 0 ? 'cell-c1r1' : idx === 1 ? 'cell-right-full' : 'cell-c1r2');
      }
    }
    s.holder.classList.toggle('visible', vis);
    s.holder.classList.toggle('maximized', isMax && sid === maximizedPaneId);
    s.holder.classList.toggle('split-focused', vis && paneIds.length > 1 && !isMax && sid === activeSessionId);
    s.holder.querySelector('.pane-badge')?.classList.toggle('disconnected', !!s.disconnected);
    const maxBtn = s.holder.querySelector('.pane-badge-max');
    if (maxBtn) {
      maxBtn.textContent = isMax && sid === maximizedPaneId ? '⤡' : '⤢';
      maxBtn.title = isMax && sid === maximizedPaneId ? '恢复分屏布局' : '临时最大化此窗格';
    }
    s.tabEl.classList.toggle('active', inTerm && vis);
    if (inTerm && vis && s.hasUnread) {
      s.hasUnread = false;
      s.tabEl.querySelector?.('.dot')?.classList?.remove?.('unread');
    }
    const bn = s.holder.querySelector('.pane-badge-name');
    if (bn) bn.textContent = s.name;
  });

  applySplitGridStyles(stack);
  syncWorkspaceTab();
  syncMonitorUI();
  syncBroadcastUI();
  if (typeof renderBatchBar === 'function' && batchOpen) renderBatchBar();
  if (typeof syncTermSidebarSftp === 'function' && tsOpen && tsActiveTab === 'sftp') {
    syncTermSidebarSftp();
  }

  if (inTerm) {
    if (isMax) {
      sessions.get(maximizedPaneId)?.fit.fit();
    } else {
      paneIds.forEach(pid => {
        const s = sessions.get(pid);
        if (s) s.fit.fit();
      });
    }
  }
}

function addSessionToSplit(sid, zone) {
  if (!sessions.has(sid)) return;
  if (!paneIds.length && activeSessionId && sessions.has(activeSessionId)) {
    paneIds = [activeSessionId];
  }
  // 从其他工作区移出 sid
  workspaces.forEach(w => {
    if (w.id !== activeWorkspaceId) {
      w.paneIds = w.paneIds.filter(p => p !== sid);
    }
  });
  // 移出旧位置
  paneIds = paneIds.filter(p => p !== sid);
  if (paneIds.length >= 4) paneIds.shift();
  if (zone === 'left' || zone === 'top') paneIds.unshift(sid);
  else paneIds.push(sid);

  if (zone === 'left' || zone === 'right') splitDir = 'row';
  else if (zone === 'top' || zone === 'bottom') splitDir = 'col';
  maximizedPaneId = null;

  activeSessionId = sid;
  switchView('term');
  applySplitLayout();
  requestAnimationFrame(() => {
    paneIds.forEach(pid => sessions.get(pid)?.fit.fit());
    sessions.get(sid)?.term.focus();
  });
}

function activateSession(id) {
  if (!sessions.has(id)) return;
  const ov = $('conn-overlay');
  if (ov && !ov.hidden) {
    ov.hidden = true;
    stopConnTimer();
    clearTimeout(connState.fadeTimer);
    connState.activeId = null;
  }
  pendingConnects.forEach(entry => entry.tabEl?.classList?.remove?.('active'));
  const owningWs = findWorkspaceBySession(id);
  if (owningWs) {
    activateWorkspace(owningWs.id, id);
    return;
  }
  // 切换到独立标签时，保留已有 Workspace 的分屏布局
  if (activeWorkspaceId) {
    saveCurrentWsToMemory();
  }
  activeWorkspaceId = null;
  maximizedPaneId = null;
  colRatio = 0.5;
  rowRatio = 0.5;
  activeSessionId = id;
  paneIds = [id];
  switchView('term');
}

function recordClosedSession(s) {
  if (!s || !s.meta) return;
  if (s.meta.kind === 'saved' && s.meta.host?.id != null) {
    closedSessionHistory.push({ kind: 'saved', hostId: s.meta.host.id, label: s.customName ? s.name : null });
  } else if (s.meta.kind === 'local') {
    closedSessionHistory.push({ kind: 'local', shell: s.meta.shell || appSettings.localShell || runtimePlatform.default_shell, label: s.customName ? s.name : null });
  } else {
    return;
  }
  if (closedSessionHistory.length > 10) closedSessionHistory.shift();
}

async function reopenLastClosedSession() {
  const item = closedSessionHistory.pop();
  if (!item) {
    showToast('没有可恢复的已关闭标签', 'info');
    return null;
  }
  if (item.kind === 'local') {
    const shell = item.shell || appSettings.localShell || runtimePlatform.default_shell;
    return establishConnect(
      () => invoke('local_cmd_open', { shell }),
      item.label || localShellLabel(shell),
      { kind: 'local', shell },
      { skipOverlay: true, customName: !!item.label }
    );
  }
  if (item.kind === 'saved' && item.hostId != null) {
    const latest = getLatestHost(item.hostId);
    if (!latest) {
      showToast('该主机已从主机簿删除', 'error');
      return null;
    }
    return connectSavedHost(latest, item.label ? { baseName: item.label } : {});
  }
  return null;
}

async function closeSession(id) {
  const s = sessions.get(id);
  if (s) {
    s.manualClose = true;
    recordClosedSession(s);
  }
  paneIds = paneIds.filter(pid => pid !== id);
  if (maximizedPaneId === id) maximizedPaneId = null;
  workspaces.forEach(w => { w.paneIds = w.paneIds.filter(pid => pid !== id); });
  try { await invoke('ssh_disconnect', { id }); } catch (e) {}
  destroySessionDom(id);
  pruneWorkspaces();
  if (!sessions.size) broadcastEnabled = false;
  syncBroadcastUI();
  syncReconnectBanner();
  syncMonitorUI();
  if (typeof renderBatchBar === 'function' && batchOpen) renderBatchBar();
  refreshHosts();
  if (sessions.size === 0) {
    activeSessionId = null;
    paneIds = [];
    activeWorkspaceId = null;
    setStatus('未连接');
    switchView('hosts');
  } else if (activeSessionId === id) {
    const next = paneIds[0] || [...sessions.keys()][sessions.size - 1];
    activateSession(next);
  } else {
    applySplitLayout();
  }
}

function getLatestHost(hostId) {
  if (hostId == null || !Array.isArray(allHosts)) return null;
  return allHosts.find(x => x.id === hostId) || null;
}

async function duplicateSession(id, opts = {}) {
  const s = sessions.get(id);
  if (!s || !s.meta) return null;
  const m = s.meta;
  const preferredBase = s.customName ? (s.baseName || s.name) : null;
  if (m.kind === 'local') {
    const shell = m.shell || appSettings.localShell || runtimePlatform.default_shell;
    return establishConnect(
      () => invoke('local_cmd_open', { shell }),
      preferredBase || s.baseName || stripSessionSuffix(s.name),
      { kind: 'local', shell },
      { skipOverlay: true, preserveSplit: opts.preserveSplit }
    );
  }
  if (m.kind === 'saved' && m.host) {
    const latest = m.host.id != null ? getLatestHost(m.host.id) : null;
    if (m.host.id != null && Array.isArray(allHosts) && allHosts.length > 0 && !latest) {
      showToast('该主机已从主机簿删除，无法复制或重连', 'error');
      return null;
    }
    return connectSavedHost(latest || m.host, {
      baseName: preferredBase || undefined,
      preserveSplit: opts.preserveSplit,
    });
  }
  if (m.kind === 'quick' && m.host && m.auth) {
    if (m.auth.type === 'password' && !m.auth.password) {
      showToast('凭据已锁定或清除，请重新输入密码连接', 'info');
      return null;
    }
    const baseName = preferredBase || s.baseName || stripSessionSuffix(s.name);
    return establishConnect(
      connId => invoke('ssh_connect', { host: m.host, port: m.port || 22, username: m.username || 'root', auth: m.auth, jumpHostId: m.jumpHostId ?? null, forwardAgent: !!m.forwardAgent, tmuxSession: m.tmuxSession || null, connId }),
      baseName,
      m,
      {
        subtitle: `SSH ${m.username || 'root'}@${m.host}:${m.port || 22}`,
        icon: pickHostIcon({ label: baseName, hostname: m.host }),
        preserveSplit: opts.preserveSplit,
      }
    );
  }
  if (m.kind === 'bastion') {
    showToast('堡垒机一次性会话不支持复制或重连', 'info');
  }
  return null;
}

function showSessionTabMenu(e, id) {
  const s = sessions.get(id);
  if (!s) return;
  e.preventDefault();
  e.stopPropagation();
  let menu = document.getElementById('host-ctx-menu');
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'host-ctx-menu';
    document.body.appendChild(menu);
  }
  const isSplit = paneIds.length > 1 && paneIds.includes(id);
  const doSplit = async dir => {
    splitDir = dir;
    if (paneIds.length >= 2 && paneIds.includes(id)) {
      switchView('term');
      applySplitLayout();
      return;
    }
    const otherId = [...sessions.keys()].find(k => k !== id && !paneIds.includes(k))
      || [...sessions.keys()].find(k => k !== id);
    if (otherId) {
      paneIds = [id, otherId];
      activeSessionId = id;
      switchView('term');
      applySplitLayout();
    } else {
      const newId = await duplicateSession(id);
      if (newId && newId !== id) {
        paneIds = [id, newId];
        activeSessionId = id;
        switchView('term');
        applySplitLayout();
      }
    }
  };
  const items = [
    {
      label: 'Duplicate',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>',
      action: () => duplicateSession(id),
    },
    {
      label: 'Duplicate in a new window',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/></svg>',
      action: async () => {
        try {
          await invoke('open_new_window');
          showToast('已打开新窗口', 'info');
        } catch (err) { showToast(`打开新窗口失败: ${err}`); }
      },
    },
    {
      label: (typeof window !== 'undefined' && typeof window.t === 'function' ? window.t('ctx.tab_rename') : '重命名'),
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>',
      action: () => startInlineRenameSession(id),
    },
    {
      label: 'Split left / right（左右分）',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/></svg>',
      action: () => doSplit('row'),
    },
    {
      label: 'Split top / bottom（上下分）',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="12" x2="21" y2="12"/></svg>',
      action: () => doSplit('col'),
    },
    ...(isSplit ? [
      {
        label: maximizedPaneId === id ? '恢复分屏布局' : '临时最大化此窗格',
        icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/></svg>',
        action: () => toggleMaximizePane(id),
      },
      {
        label: '移出分屏（恢复为独立标签）',
        icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/><path d="M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5"/></svg>',
        action: () => detachFromSplit(id),
      },
      {
        label: '仅显示此窗格（取消其他分屏）',
        icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="18" height="18" rx="2"/></svg>',
        action: () => exitSplit(id),
      },
    ] : []),
    { sep: true },
    {
      label: 'Close',
      danger: true,
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>',
      action: () => closeSession(id),
    },
  ];
  menu.innerHTML = '';
  items.forEach(it => {
    if (it.sep) {
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      menu.appendChild(sep);
      return;
    }
    const b = document.createElement('button');
    b.className = 'ctx-item' + (it.danger ? ' danger' : '');
    b.innerHTML = `<span class="ctx-icon">${it.icon}</span><span>${escapeHtml(it.label)}</span>`;
    b.addEventListener('click', ev => {
      ev.stopPropagation();
      hideHostCtxMenu();
      it.action();
    });
    menu.appendChild(b);
  });
  menu.hidden = false;
  const rect = menu.getBoundingClientRect();
  const x = Math.min(e.clientX, window.innerWidth - rect.width - 8);
  const y = Math.min(e.clientY, window.innerHeight - rect.height - 8);
  menu.style.left = `${Math.max(8, x)}px`;
  menu.style.top = `${Math.max(8, y)}px`;
}

function destroySessionDom(id) {
  const s = sessions.get(id);
  if (!s) return;
  if (typeof cancelAutoReconnect === 'function') cancelAutoReconnect(id);
  try { s.unlistenData?.(); } catch (e) {}
  try { s.unlistenClosed?.(); } catch (e) {}
  s.highlights?.dispose();
  s.term.dispose();
  s.holder.remove();
  s.tabEl.remove();
  sessions.delete(id);
}

/* ================= Termix 风格连接动画与实时日志 ================= */
const STAGE_PROGRESS = {
  tcp: { info: 18, ok: 32, label: 'TCP' },
  kex: { info: 45, ok: 56, label: 'KEX' },
  hostkey: { info: 62, ok: 70, label: 'KEY' },
  auth: { info: 76, ok: 86, label: 'AUTH' },
  pty: { info: 92, ok: 96, label: 'PTY' },
  done: { info: 100, ok: 100, label: 'OK' },
  error: { info: null, ok: null, label: 'ERR' },
};
let connState = {
  activeId: null,
  logs: [],
  logsOpen: false,
  timer: null,
  startMs: 0,
  fadeTimer: null,
  retryFn: null,
  progress: 0,
};

function formatLogTs(ms) {
  const d = new Date(ms || Date.now());
  const p = (n, w = 2) => String(n).padStart(w, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(d.getMilliseconds(), 3)}`;
}

function setConnLogsOpen(open) {
  connState.logsOpen = !!open;
  const panel = $('conn-logs-panel');
  const btn = $('conn-toggle-logs');
  if (panel) panel.hidden = !connState.logsOpen;
  if (btn) {
    btn.classList.toggle('active', connState.logsOpen);
    btn.textContent = window.t(connState.logsOpen ? 'conn.hide_logs' : 'conn.show_logs');
  }
  if (connState.logsOpen) {
    const body = $('conn-logs-body');
    if (body) body.scrollTop = body.scrollHeight;
  }
}

function appendConnLog({ ts, stage, level, message }) {
  const body = $('conn-logs-body');
  const tag = (STAGE_PROGRESS[stage]?.label || stage || 'INFO').toUpperCase();
  const lvl = ['ok', 'warn', 'error', 'info'].includes(level) ? level : 'info';
  const entry = { ts: ts || Date.now(), stage, level: lvl, tag, message: String(message || '') };
  connState.logs.push(entry);

  if (body) {
    const row = document.createElement('div');
    row.className = `conn-log-line ${lvl}`;
    row.innerHTML =
      `<span class="conn-log-ts">${formatLogTs(entry.ts)}</span>` +
      `<span class="conn-log-tag">${escapeHtml(tag)}</span>` +
      `<span class="conn-log-msg">${escapeHtml(entry.message)}</span>`;
    body.appendChild(row);
    body.scrollTop = body.scrollHeight;
  }

  const sp = STAGE_PROGRESS[stage];
  if (sp) {
    const nextPct = lvl === 'ok' ? sp.ok : sp.info;
    if (typeof nextPct === 'number' && nextPct > connState.progress) {
      connState.progress = nextPct;
      const bar = $('conn-bar-fill');
      if (bar) bar.style.width = `${nextPct}%`;
    }
  }
  if (lvl !== 'error') {
    const st = $('conn-stage-text');
    if (st) st.textContent = entry.message.split('\n')[0];
  }
  if (stage === 'done' || (stage === 'pty' && lvl === 'ok')) {
    $('conn-node-right')?.classList.add('active');
  }
}

function stopConnTimer() {
  if (connState.timer) {
    clearInterval(connState.timer);
    connState.timer = null;
  }
}

function showConnOverlay({ connId, title, subtitle, icon, retryFn = null }) {
  clearTimeout(connState.fadeTimer);
  stopConnTimer();
  connState.activeId = connId;
  connState.logs = [];
  connState.retryFn = retryFn;
  connState.progress = 10;
  connState.startMs = Date.now();

  const ov = $('conn-overlay');
  if (!ov) return;
  ov.classList.remove('fade-out', 'state-success', 'state-error');
  ov.classList.add('state-connecting');
  ov.hidden = false;

  const ic = icon || { cls: 'icon-blue', svg: '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3" width="20" height="8" rx="2"/><rect x="2" y="13" width="20" height="8" rx="2"/><line x1="6" y1="7" x2="6.01" y2="7"/><line x1="6" y1="17" x2="6.01" y2="17"/></svg>' };
  const iconEl = $('conn-icon');
  if (iconEl) {
    iconEl.className = `conn-icon ${ic.cls}`;
    iconEl.innerHTML = ic.svg;
  }
  if ($('conn-title')) $('conn-title').textContent = title || 'SSH';
  if ($('conn-subtitle')) $('conn-subtitle').textContent = subtitle || '';
  if ($('conn-bar-fill')) $('conn-bar-fill').style.width = '10%';
  $('conn-node-left')?.classList.add('active');
  $('conn-node-right')?.classList.remove('active');
  if ($('conn-stage-text')) $('conn-stage-text').textContent = window.t('conn.preparing');
  if ($('conn-elapsed')) $('conn-elapsed').textContent = '0.0s';
  if ($('conn-error-banner')) { $('conn-error-banner').hidden = true; $('conn-error-banner').textContent = ''; }
  if ($('conn-actions')) $('conn-actions').hidden = true;
  if ($('conn-retry-btn')) $('conn-retry-btn').hidden = !retryFn;
  if ($('conn-logs-body')) $('conn-logs-body').innerHTML = '';
  setConnLogsOpen(false);

  switchView('term');
  appendConnLog({ ts: Date.now(), stage: 'tcp', level: 'info', message: `${window.t('conn.preparing')} ${subtitle || title || ''}`.trim() });

  connState.timer = setInterval(() => {
    const el = $('conn-elapsed');
    if (el) el.textContent = `${((Date.now() - connState.startMs) / 1000).toFixed(1)}s`;
  }, 100);
}

function finishConnOverlaySuccess(connId, onDone) {
  if (connState.activeId !== connId) { if (onDone) onDone(); return; }
  stopConnTimer();
  const ov = $('conn-overlay');
  if (!ov) { if (onDone) onDone(); return; }
  connState.progress = 100;
  if ($('conn-bar-fill')) $('conn-bar-fill').style.width = '100%';
  $('conn-node-right')?.classList.add('active');
  if ($('conn-stage-text')) $('conn-stage-text').textContent = window.t('conn.connected');
  ov.classList.remove('state-connecting', 'state-error');
  ov.classList.add('state-success');
  connState.fadeTimer = setTimeout(() => {
    if (connState.activeId !== connId) return;
    ov.classList.add('fade-out');
    connState.fadeTimer = setTimeout(() => {
      if (connState.activeId !== connId) return;
      ov.hidden = true;
      ov.classList.remove('fade-out', 'state-success');
      connState.activeId = null;
      if (onDone) onDone();
    }, 260);
  }, 300);
}

function finishConnOverlayError(connId, msg) {
  if (connState.activeId !== connId) return;
  stopConnTimer();
  const ov = $('conn-overlay');
  if (!ov) return;
  ov.classList.remove('state-connecting', 'state-success');
  ov.classList.add('state-error');
  const firstLine = String(msg || '').split('\n')[0];
  if ($('conn-stage-text')) $('conn-stage-text').textContent = `${window.t('conn.failed')}: ${firstLine}`;
  const banner = $('conn-error-banner');
  if (banner) {
    banner.textContent = String(msg || '');
    banner.hidden = false;
  }
  const hasSameErr = connState.logs.some(l => l.level === 'error' && l.message === String(msg || ''));
  if (!hasSameErr) {
    appendConnLog({ ts: Date.now(), stage: 'error', level: 'error', message: String(msg || '') });
  }
  if ($('conn-actions')) $('conn-actions').hidden = false;
  // 失败时自动展开日志，方便用户直接排查
  setConnLogsOpen(true);
}

const pendingConnects = new Map();
let activeConnectCount = 0;

function removePendingEntry(connId) {
  const entry = pendingConnects.get(connId);
  if (!entry) return;
  pendingConnects.delete(connId);
  try { entry.tabEl?.remove?.(); } catch (e) {}
}

function clearErroredPendingTabs() {
  for (const [cid, entry] of [...pendingConnects.entries()]) {
    if (entry.state === 'error') removePendingEntry(cid);
  }
}

function renderConnOverlayFromEntry(entry) {
  if (!entry) return;
  clearTimeout(connState.fadeTimer);
  stopConnTimer();
  connState.activeId = entry.connId;
  connState.logs = entry.logs;
  connState.retryFn = entry.retryFn;
  connState.progress = entry.progress;
  connState.startMs = entry.startMs;

  const ov = $('conn-overlay');
  if (!ov) return;
  ov.classList.remove('fade-out', 'state-connecting', 'state-success', 'state-error');
  ov.classList.add(entry.state === 'error' ? 'state-error' : 'state-connecting');
  ov.hidden = false;

  const ic = entry.icon || { cls: 'icon-blue', svg: '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3" width="20" height="8" rx="2"/><rect x="2" y="13" width="20" height="8" rx="2"/><line x1="6" y1="7" x2="6.01" y2="7"/><line x1="6" y1="17" x2="6.01" y2="17"/></svg>' };
  const iconEl = $('conn-icon');
  if (iconEl) { iconEl.className = `conn-icon ${ic.cls}`; iconEl.innerHTML = ic.svg; }
  if ($('conn-title')) $('conn-title').textContent = entry.displayName || 'SSH';
  if ($('conn-subtitle')) $('conn-subtitle').textContent = entry.subtitle || '';
  if ($('conn-bar-fill')) $('conn-bar-fill').style.width = `${entry.progress}%`;
  if ($('conn-elapsed')) $('conn-elapsed').textContent = `${((Date.now() - entry.startMs) / 1000).toFixed(1)}s`;
  if ($('conn-retry-btn')) $('conn-retry-btn').hidden = !entry.retryFn;
  if ($('conn-actions')) $('conn-actions').hidden = entry.state !== 'error';
  if ($('conn-error-banner')) {
    $('conn-error-banner').hidden = !entry.errorMsg;
    $('conn-error-banner').textContent = entry.errorMsg || '';
  }
  const body = $('conn-logs-body');
  if (body) {
    body.innerHTML = '';
    entry.logs.forEach(l => {
      const row = document.createElement('div');
      row.className = `conn-log-line ${l.level}`;
      row.innerHTML =
        `<span class="conn-log-ts">${formatLogTs(l.ts)}</span>` +
        `<span class="conn-log-tag">${escapeHtml(l.tag)}</span>` +
        `<span class="conn-log-msg">${escapeHtml(l.message)}</span>`;
      body.appendChild(row);
    });
    body.scrollTop = body.scrollHeight;
  }
  setConnLogsOpen(entry.state === 'error');
  if (entry.state === 'connecting') {
    connState.timer = setInterval(() => {
      const el = $('conn-elapsed');
      if (el) el.textContent = `${((Date.now() - entry.startMs) / 1000).toFixed(1)}s`;
    }, 100);
  }
}

function hideConnOverlay() {
  clearTimeout(connState.fadeTimer);
  stopConnTimer();
  connState.activeId = null;
  const ov = $('conn-overlay');
  if (ov) {
    ov.hidden = true;
    ov.classList.remove('fade-out', 'state-connecting', 'state-success', 'state-error');
  }
}

$('conn-toggle-logs')?.addEventListener('click', () => setConnLogsOpen(!connState.logsOpen));
$('conn-copy-logs')?.addEventListener('click', async () => {
  const text = connState.logs.map(l => `[${formatLogTs(l.ts)}] [${l.tag}] ${l.message}`).join('\n');
  try {
    await navigator.clipboard.writeText(text);
    showToast(window.t('conn.copied'), 'info');
  } catch (e) {}
});
$('conn-back-btn')?.addEventListener('click', () => {
  if (connState.activeId && pendingConnects.get(connState.activeId)?.state === 'error') {
    removePendingEntry(connState.activeId);
  } else {
    clearErroredPendingTabs();
  }
  hideConnOverlay();
  if (sessions.size > 0 && activeSessionId && sessions.has(activeSessionId)) {
    activateSession(activeSessionId);
  } else {
    switchView('hosts');
  }
});
$('conn-retry-btn')?.addEventListener('click', async () => {
  const fn = connState.retryFn;
  if (connState.activeId && pendingConnects.get(connState.activeId)?.state === 'error') {
    removePendingEntry(connState.activeId);
  }
  if (fn) await fn();
});

listen('ssh-connect-log', ev => {
  const p = ev.payload;
  if (!p?.conn_id) return;
  const entry = pendingConnects.get(p.conn_id);
  if (entry) {
    const tag = (STAGE_PROGRESS[p.stage]?.label || p.stage || 'INFO').toUpperCase();
    const lvl = ['ok', 'warn', 'error', 'info'].includes(p.level) ? p.level : 'info';
    entry.logs.push({ ts: p.ts || Date.now(), stage: p.stage, level: lvl, tag, message: String(p.message || '') });
    const sp = STAGE_PROGRESS[p.stage];
    if (sp) {
      const nextPct = lvl === 'ok' ? sp.ok : sp.info;
      if (typeof nextPct === 'number' && nextPct > entry.progress) entry.progress = nextPct;
    }
  }
  if (connState.activeId === p.conn_id) appendConnLog(p);
});

const authPromptQueue = [];
let activeAuthPrompt = null;

function flushNextAuthPrompt() {
  if (activeAuthPrompt || !authPromptQueue.length) return;
  const req = authPromptQueue.shift();
  activeAuthPrompt = req;
  const prompts = Array.isArray(req.prompts) ? req.prompts : [];
  const intro = req.instructions
    ? `<div style="font-size:12px;color:var(--text-muted);white-space:pre-wrap;margin-bottom:10px">${escapeHtml(req.instructions)}</div>`
    : '';
  const fields = prompts.map((p, i) =>
    `<label>${escapeHtml(p.prompt || `提示 ${i + 1}`)}<input id="ki-ans-${i}" type="${p.echo ? 'text' : 'password'}" autocomplete="off" spellcheck="false"></label>`
  ).join('');
  let settled = false;
  const respond = responses => {
    if (settled) return;
    settled = true;
    activeAuthPrompt = null;
    subModalOnCancel = null;
    invoke('ssh_auth_prompt_respond', { requestId: req.request_id, responses }).catch(() => {});
    flushNextAuthPrompt();
  };
  openSubModal(
    req.name || '交互式 / MFA 认证',
    intro + fields,
    '提交',
    () => {
      const answers = prompts.map((_, i) => $(`ki-ans-${i}`)?.value ?? '');
      respond(answers);
      closeSubModal();
    },
    () => respond(null)
  );
  setTimeout(() => {
    const first = $('ki-ans-0');
    if (first) first.focus();
    prompts.forEach((_, i) => {
      const el = $(`ki-ans-${i}`);
      el?.addEventListener('keydown', e => {
        if (e.key === 'Enter') {
          e.preventDefault();
          $('sub-modal-ok')?.click();
        }
      });
    });
  }, 40);
}

function handleAuthPromptEvent(req) {
  if (!req?.request_id) return;
  authPromptQueue.push(req);
  flushNextAuthPrompt();
}

listen('ssh-auth-prompt', ev => handleAuthPromptEvent(ev.payload));

async function establishConnect(promiseOrFactory, name, meta = null, opts = {}) {
  clearErroredPendingTabs();
  const baseName = String(opts.baseName ?? name ?? '').trim() || 'session';
  const displayName = nextUniqueSessionName(baseName);
  const btn = $('modal-connect');
  activeConnectCount++;
  btn.disabled = true;
  btn.textContent = '连接中…';
  setStatus(`正在连接 ${displayName} …`);

  const useOverlay = !opts.skipOverlay;
  const connId = `c-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
  const icon = opts.icon || (meta?.host ? pickHostIcon(meta.host) : pickHostIcon({ label: name }));
  const retryFn = opts.retryFn !== undefined ? opts.retryFn : (() => establishConnect(promiseOrFactory, baseName, meta, { ...opts, baseName }));
  const subtitle = opts.subtitle || (() => {
    if (meta?.kind === 'saved' && meta.host) {
      return `SSH ${meta.host.username || 'root'}@${meta.host.hostname}:${meta.host.port || 22}`;
    }
    if (meta?.kind === 'quick' && meta.host) {
      return `SSH ${meta.username || 'root'}@${meta.host}:${meta.port || 22}`;
    }
    if (meta?.kind === 'bastion') {
      return `SSH ${displayName}`;
    }
    return displayName;
  })();

  let pendingTab = null;
  const entry = {
    connId,
    displayName,
    subtitle,
    icon,
    retryFn,
    tabEl: null,
    state: 'connecting',
    cancelled: false,
    progress: 10,
    startMs: Date.now(),
    logs: [],
    errorMsg: '',
    hostId: meta?.kind === 'saved' ? meta.host?.id ?? null : null,
  };
  pendingConnects.set(connId, entry);

  if ($('session-tabs')) {
    pendingTab = document.createElement('button');
    pendingTab.className = 'session-tab connecting active';
    pendingTab.dataset.state = 'connecting';
    pendingTab.innerHTML = '<span class="dot connecting"></span><span class="tab-name"></span><span class="tab-close" title="取消连接">×</span>';
    pendingTab.querySelector('.tab-name').textContent = displayName;
    entry.tabEl = pendingTab;
    pendingTab.addEventListener('click', e => {
      if (e.target.closest?.('.tab-close')) {
        entry.cancelled = true;
        if (entry.hostId != null && connectingHosts.get(entry.hostId)?.connId === connId) {
          connectingHosts.delete(entry.hostId);
        }
        const wasCurrent = connState.activeId === connId || pendingTab.classList.contains('active');
        removePendingEntry(connId);
        if (connState.activeId === connId) hideConnOverlay();
        if (wasCurrent) {
          if (sessions.size > 0 && activeSessionId && sessions.has(activeSessionId)) {
            activateSession(activeSessionId);
          } else {
            switchView('hosts');
          }
        }
        return;
      }
      if (useOverlay) {
        switchView('term');
        sessions.forEach(sv => sv.tabEl.classList.remove('active'));
        document.getElementById('workspace-tab')?.classList.remove('active');
        pendingConnects.forEach(pe => pe.tabEl?.classList?.remove?.('active'));
        pendingTab.classList.add('active');
        renderConnOverlayFromEntry(entry);
      }
    });
    $('session-tabs').appendChild(pendingTab);
  }

  if (useOverlay) {
    hideModal();
    showConnOverlay({ connId, title: displayName, subtitle, icon, retryFn });
    entry.logs = connState.logs;
    if (pendingTab) {
      sessions.forEach(sv => sv.tabEl.classList.remove('active'));
      document.getElementById('workspace-tab')?.classList.remove('active');
      pendingConnects.forEach(pe => pe.tabEl?.classList?.remove?.('active'));
      pendingTab.classList.add('active');
    }
  } else {
    showToast(`正在连接 ${displayName} …`, 'info');
  }

  try {
    if (opts._hostToken) opts._hostToken.connId = connId;
    const promise = typeof promiseOrFactory === 'function' ? promiseOrFactory(connId) : promiseOrFactory;
    const id = await promise;
    if (entry.cancelled) {
      try { await invoke('ssh_disconnect', { id }); } catch (e) {}
      return null;
    }
    const dom = makeSessionDom(displayName);
    if (pendingTab?.parentNode) pendingTab.replaceWith(dom.tabEl);
    pendingConnects.delete(connId);
    const sess = { name: displayName, baseName, customName: !!opts.customName, ...dom, meta };
    sessions.set(id, sess);
    applySessionEnvStyle(sess);

    // 若为分屏内原位重连，保留原有分屏布局，避免收起其他在线窗格
    if (!opts.preserveSplit) {
      activateSession(id);
    }

    sess.term.onData(d => {
      if (typeof trackTerminalCommandInput === 'function') trackTerminalCommandInput(id, d);
      sendTerminalInput(id, d);
    });
    if (sess.term.parser?.registerOscHandler) {
      sess.term.parser.registerOscHandler(7, data => {
        const nextCwd = parseOsc7Path(data);
        if (nextCwd) {
          sess.cwd = nextCwd;
          if (tsOpen && tsActiveTab === 'sftp' && sftpFollowCwd && id === activeSessionId) {
            const active = getActiveSftpHost();
            if (active && tsSftpDirectory?.hostId === active.id && tsSftpDirectory?.path !== nextCwd) {
              tsSftpLoadDir(nextCwd, active);
            }
          }
        }
        return false;
      });
    }
    sess.term.onResize(({ cols, rows }) => {
      if (!sess.disconnected) invoke('ssh_resize', { id, cols, rows });
    });

    sess.highlights = installHighlights(sess.term);
    sess.unlistenData = await listen(`ssh-data-${id}`, ev => {
      // xterm 负责跨包 UTF-8 和 ANSI 解析，高亮只读已解析的缓冲区。
      sess.term.write(fromBase64(ev.payload));
      const visibleNow = $('term-view')?.classList.contains('active') && paneIds.includes(id);
      if (!visibleNow && !sess.disconnected && !sess.manualClose) {
        if (!sess.hasUnread) {
          sess.hasUnread = true;
          sess.tabEl.querySelector?.('.dot')?.classList?.add?.('unread');
          const ws = findWorkspaceBySession(id);
          if (ws && ws.id !== activeWorkspaceId) syncWorkspaceTab();
        }
      }
    });
    sess.unlistenClosed = await listen(`ssh-closed-${id}`, () => {
      if (sess.manualClose || sess.disconnected) return;
      sess.disconnected = true;
      sess.term.options.disableStdin = true;
      syncMonitorUI();
      sess.tabEl.querySelector('.dot')?.classList.add('disconnected');
      sess.holder.querySelector('.pane-badge')?.classList.add('disconnected');
      sess.term.writeln('\r\n\x1b[33m[连接已断开 — 已保留历史输出，可点击下方「重新连接」]\x1b[0m');
      syncBroadcastUI();
      if (typeof scheduleAutoReconnect === 'function' && appSettings.autoReconnect) {
        scheduleAutoReconnect(id);
      }
      syncReconnectBanner();
      refreshHosts();
    });
    // 监听就绪后再通知后端开始推流，彻底消除首屏 MOTD/提示符丢失竞态
    invoke('ssh_attach', { id }).catch(() => {});

    sess.tabEl.addEventListener('click', e => {
      if (e.target.closest?.('.tab-rename-input')) return;
      if (e.target.closest?.('.tab-close')) closeSession(id);
      else activateSession(id);
    });
    sess.tabEl.addEventListener('auxclick', e => {
      if (e.button === 1) {
        e.preventDefault();
        e.stopPropagation();
        closeSession(id);
      }
    });
    sess.tabEl.addEventListener('dblclick', e => {
      if (e.target.classList.contains('tab-close') || e.target.closest?.('.tab-rename-input')) return;
      e.stopPropagation();
      duplicateSession(id);
    });
    sess.tabEl.addEventListener('keydown', e => {
      if (e.key === 'F2') {
        e.preventDefault();
        e.stopPropagation();
        startInlineRenameSession(id);
      }
    });
    sess.holder.addEventListener('mousedown', () => {
      if (paneIds.length > 1 && paneIds.includes(id) && activeSessionId !== id) {
        activeSessionId = id;
        syncMonitorUI();
        syncReconnectBanner();
        syncBroadcastUI();
        if (tsOpen && tsActiveTab === 'sftp') syncTermSidebarSftp();
        sessions.forEach((sv, sid) => sv.holder.classList.toggle('split-focused', !maximizedPaneId && sid === activeSessionId));
      }
    });
    sess.holder.querySelector('.pane-badge-max')?.addEventListener('click', e => {
      e.stopPropagation();
      toggleMaximizePane(id);
    });
    sess.holder.querySelector('.pane-badge-close')?.addEventListener('click', e => {
      e.stopPropagation();
      detachFromSplit(id);
    });
    // 丝滑指针拖拽：从顶部标签或窗格右上角徽标直接拖入终端区左右/上下分屏，拖回顶栏则移出分屏
    attachPointerSplitDrag(sess.tabEl, id, sess.name, e => !e.target.closest?.('.tab-close, .tab-rename-input'));
    const badgeEl = sess.holder.querySelector('.pane-badge');
    if (badgeEl) {
      attachPointerSplitDrag(badgeEl, id, sess.name, e => !e.target.closest?.('.pane-badge-close, .pane-badge-max'));
      badgeEl.addEventListener('dblclick', e => {
        if (e.target.closest?.('.pane-badge-close, .pane-badge-max')) return;
        e.stopPropagation();
        toggleMaximizePane(id);
      });
      badgeEl.addEventListener('contextmenu', e => {
        if (paneIds.length > 1 && paneIds.includes(id)) showSessionTabMenu(e, id);
      });
    }
    sess.tabEl.addEventListener('contextmenu', e => showSessionTabMenu(e, id));

    sess.term.writeln(`\x1b[32m已连接 ${displayName}（会话 ${id}）\x1b[0m\r\n`);
    setStatus(`已连接 ${displayName}`);
    hideModal();
    refreshHosts();
    if (useOverlay) {
      finishConnOverlaySuccess(connId, () => {
        sess.fit.fit();
        sess.term.focus();
      });
    }
    return id;
  } catch (err) {
    const fullMsg = String(err);
    const msg = fullMsg.split('\n')[0];
    if (entry.cancelled) {
      removePendingEntry(connId);
      return null;
    }
    if (useOverlay) {
      entry.state = 'error';
      entry.errorMsg = fullMsg;
      if (pendingTab) {
        pendingTab.dataset.state = 'error';
        pendingTab.classList.remove('connecting');
        const dot = pendingTab.querySelector('.dot');
        if (dot) { dot.classList.remove('connecting'); dot.classList.add('error'); }
        const closeBtn = pendingTab.querySelector('.tab-close');
        if (closeBtn) closeBtn.title = '关闭';
      }
      finishConnOverlayError(connId, fullMsg);
    } else {
      removePendingEntry(connId);
      showConnError(msg);
    }
    setStatus(`连接失败: ${msg}`);
    return null;
  } finally {
    activeConnectCount = Math.max(0, activeConnectCount - 1);
    if (activeConnectCount === 0) {
      btn.disabled = false;
      btn.textContent = window.t('modal.btn_connect');
    }
  }
}

const connectingHosts = new Map();
async function connectSavedHost(h, opts = {}) {
  const target = (h?.id != null && getLatestHost(h.id)) || h;
  if (vaultState.enabled && !vaultState.unlocked) {
    openVaultUnlockModal({ onSuccess: () => connectSavedHost(target, opts) });
    return null;
  }
  if (connectingHosts.has(target.id)) {
    showToast('正在连接中，请稍候…', 'info');
    return null;
  }
  const name = opts.baseName || target.label || `${target.username}@${target.hostname}`;
  const token = { connId: null };
  connectingHosts.set(target.id, token);
  try {
    let hasSecret = true;
    try { hasSecret = await invoke('host_has_secret', { hostId: target.id }); } catch (e) {}
    if (hasSecret || target.auth_type === 'key' || target.auth_type === 'agent' || target.auth_type === 'keyboard_interactive') {
      return await establishConnect(
        connId => invoke('ssh_connect_saved', { hostId: target.id, connId }),
        name,
        { kind: 'saved', host: target },
        {
          subtitle: `SSH ${target.username || 'root'}@${target.hostname}:${target.port || 22}`,
          icon: pickHostIcon(target),
          baseName: name,
          customName: !!opts.baseName,
          preserveSplit: opts.preserveSplit,
          skipOverlay: opts.skipOverlay,
          _hostToken: token,
          retryFn: () => connectSavedHost(getLatestHost(target.id) || target, opts),
        }
      );
    }
    openModalForConnect(target, '该主机未存密码，请填写后连接');
    return null;
  } finally {
    if (connectingHosts.get(target.id) === token) {
      connectingHosts.delete(target.id);
    }
  }
}

/* ================= Xshell 快速命令栏 (Quick Command Set) ================= */
let qcVisible = true;
let qcActiveGroup = '__ALL__';

async function refreshQuickCmdBar() {
  const bar = $('quick-cmd-bar');
  const toggleBtn = $('btn-toggle-qc');
  if (!bar) return;
  bar.hidden = !qcVisible;
  toggleBtn?.classList.toggle('collapsed', !qcVisible);
  if (toggleBtn) toggleBtn.title = qcVisible ? '收起快速命令栏' : '展开快速命令栏';
  if (!qcVisible) return;

  let items = [];
  try {
    items = await invoke('snippet_list');
  } catch (e) {}

  // 命令集（分组）下拉框
  const sel = $('qc-group-select');
  const groups = [...new Set(items.map(i => i.group_name || '默认'))];
  if (qcActiveGroup !== '__ALL__' && !groups.includes(qcActiveGroup)) {
    qcActiveGroup = '__ALL__';
  }
  sel.innerHTML =
    `<option value="__ALL__">全部命令集</option>` +
    groups.map(g => `<option value="${escapeHtml(g)}">${escapeHtml(g)}</option>`).join('');
  sel.value = qcActiveGroup;

  const listEl = $('qc-buttons');
  listEl.innerHTML = '';
  const filtered = qcActiveGroup === '__ALL__'
    ? items
    : items.filter(i => (i.group_name || '默认') === qcActiveGroup);

  if (!filtered.length) {
    const empty = document.createElement('span');
    empty.style.cssText = 'font-size:11px;color:var(--text-muted);padding:0 4px';
    empty.textContent = '点击右侧 + 新增快速命令（与 Snippets 同步）';
    listEl.appendChild(empty);
    return;
  }

  filtered.forEach(sn => {
    const b = document.createElement('button');
    b.className = 'qc-btn';
    b.textContent = sn.label;
    b.title = `${sn.command}\n\n左键：执行（自动回车）\n右键：仅填入不回车`;
    b.addEventListener('click', () => {
      runSnippetWithVars(sn.command, { exec: true, title: sn.label });
    });
    b.addEventListener('contextmenu', e => {
      e.preventDefault();
      runSnippetWithVars(sn.command, { exec: false, title: sn.label });
    });
    listEl.appendChild(b);
  });
}

$('qc-group-select')?.addEventListener('change', e => {
  qcActiveGroup = e.target.value;
  refreshQuickCmdBar();
});

$('qc-add-btn')?.addEventListener('click', () => {
  const defaultGroup = qcActiveGroup === '__ALL__' ? '默认' : qcActiveGroup;
  openSubModal(
    '新增快速命令',
    `<div class="form-grid"><label>按钮名称<input id="sn-label" placeholder="查看磁盘"></label>` +
    `<label>命令集分组<input id="sn-group" value="${escapeHtml(defaultGroup)}"></label></div>` +
    `<label>命令内容<textarea id="sn-cmd" placeholder="df -h"></textarea></label>`,
    '保存',
    async () => {
      const label = $('sn-label').value.trim();
      const command = $('sn-cmd').value.trim();
      if (!label || !command) { showToast('请填写名称和命令'); return; }
      try {
        await invoke('snippet_save', {
          input: { id: null, label, group_name: $('sn-group').value.trim() || '默认', command },
        });
        closeSubModal();
        refreshQuickCmdBar();
        showToast(`已添加「${label}」`, 'info');
      } catch (err) { showToast(`保存失败: ${err}`); }
    }
  );
  setTimeout(() => $('sn-label')?.focus(), 50);
});

$('btn-toggle-qc')?.addEventListener('click', () => {
  qcVisible = !qcVisible;
  saveSetting('qcVisible', String(qcVisible));
  refreshQuickCmdBar();
  requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
});

/* 终端快捷 Snippets 抽屉 */
$('btn-term-snippets').addEventListener('click', async () => {
  const drawer = $('snippet-drawer');
  if (!drawer.hidden) { drawer.hidden = true; return; }
  const list = $('drawer-list');
  list.innerHTML = '';
  try {
    const items = await invoke('snippet_list');
    if (!items.length) {
      list.innerHTML = '<div style="color:#6b7690;font-size:12px;padding:12px;text-align:center">暂无 Snippet，去左侧 Snippets 页面新增</div>';
    } else {
      items.forEach(s => {
        const b = document.createElement('button');
        b.className = 'drawer-item';
        b.innerHTML = `<div class="dn">${escapeHtml(s.label)}</div><div class="dc">${escapeHtml(s.command)}</div>`;
        b.addEventListener('click', () => {
          runSnippetWithVars(s.command, { exec: true, title: s.label });
          drawer.hidden = true;
        });
        list.appendChild(b);
      });
    }
  } catch (e) {
    list.innerHTML = `<div style="color:#f87171;padding:10px">${escapeHtml(e)}</div>`;
  }
  drawer.hidden = false;
});
$('btn-close-drawer').addEventListener('click', () => { $('snippet-drawer').hidden = true; });

const SNIPPET_VAR_RE = /\{\{\s*([a-zA-Z0-9_\u4e00-\u9fa5-]+)(?::([^}]*))?\s*\}\}/g;
const snippetVarCache = new Map();

function extractSnippetVars(template) {
  const seen = new Set();
  const vars = [];
  for (const m of String(template || '').matchAll(SNIPPET_VAR_RE)) {
    const name = m[1];
    if (!seen.has(name)) {
      seen.add(name);
      vars.push({ name, defaultValue: m[2] != null ? m[2] : '' });
    }
  }
  return vars;
}

function applySnippetVars(template, values = {}) {
  return String(template || '').replace(SNIPPET_VAR_RE, (_, name, defVal) => {
    const v = values[name];
    return v != null ? String(v) : (defVal != null ? String(defVal) : '');
  });
}

function runSnippetWithVars(rawCommand, { exec = true, title = '' } = {}) {
  if (!activeSessionId || !sessions.has(activeSessionId) || sessions.get(activeSessionId).disconnected) {
    showToast('当前没有活动终端会话');
    return false;
  }
  const vars = extractSnippetVars(rawCommand);
  if (!vars.length) {
    return sendToActiveTerminal(exec ? rawCommand + '\n' : rawCommand);
  }
  const fieldsHtml = vars.map((v, i) => {
    const initVal = snippetVarCache.has(v.name) ? snippetVarCache.get(v.name) : v.defaultValue;
    return `<label>${escapeHtml(v.name)}<input class="sn-var-input mono" data-var="${escapeHtml(v.name)}" data-idx="${i}" type="text" value="${escapeHtml(initVal)}" placeholder="${escapeHtml(v.defaultValue || `输入 ${v.name}`)}"></label>`;
  }).join('');
  const readVals = () => {
    const vals = {};
    document.querySelectorAll('.sn-var-input').forEach(inp => {
      vals[inp.dataset.var] = inp.value;
    });
    return vals;
  };
  openSubModal(
    `参数化命令${title ? ' · ' + title : ''}`,
    fieldsHtml +
    `<div style="font-size:11px;color:var(--text-muted);margin:8px 0 4px">命令预览</div>` +
    `<pre id="sn-var-preview" class="mono" style="margin:0;padding:8px 10px;border-radius:6px;background:var(--bg-input);border:1px solid var(--border-strong);color:var(--text-strong);font-size:11.5px;white-space:pre-wrap;word-break:break-all"></pre>`,
    exec ? '执行命令' : '填入终端',
    () => {
      const vals = readVals();
      Object.entries(vals).forEach(([k, v]) => snippetVarCache.set(k, v));
      const rendered = applySnippetVars(rawCommand, vals);
      closeSubModal();
      switchView('term');
      sendToActiveTerminal(exec ? rendered + '\n' : rendered);
    }
  );
  setTimeout(() => {
    const updatePreview = () => {
      const pv = $('sn-var-preview');
      if (pv) pv.textContent = applySnippetVars(rawCommand, readVals());
    };
    const inputs = [...document.querySelectorAll('.sn-var-input')];
    inputs.forEach(inp => {
      inp.addEventListener('input', updatePreview);
      inp.addEventListener('keydown', e => {
        if (e.key === 'Enter') { e.preventDefault(); $('sub-modal-ok')?.click(); }
      });
    });
    updatePreview();
    inputs[0]?.focus();
    inputs[0]?.select?.();
  }, 30);
  return true;
}

function sendToActiveTerminal(text) {
  if (!activeSessionId || !sessions.has(activeSessionId) || sessions.get(activeSessionId).disconnected) {
    showToast('当前没有活动终端会话');
    return false;
  }
  invoke('ssh_write', { id: activeSessionId, data: toBase64(new TextEncoder().encode(text)) });
  activateSession(activeSessionId);
  return true;
}

/* ================= 主机簿渲染 ================= */
const HOST_BADGE_PALETTES = [
  'badge-amber',
  'badge-azure',
  'badge-emerald',
  'badge-coral',
  'badge-indigo',
  'badge-teal',
  'badge-rose',
  'badge-slate',
];

// Termix 风格几何纹章 SVG 集合（白底半透明叠层，适配卡片 30px 与连接页 44px）
const HOST_BADGE_EMBLEMS = [
  // 0: Rosette Mandala（八芒几何花窗纹章）
  '<svg viewBox="0 0 24 24" fill="none"><g transform="translate(12 12)"><rect x="-5.6" y="-5.6" width="11.2" height="11.2" rx="1.6" fill="rgba(255,255,255,0.28)"/><rect x="-5.6" y="-5.6" width="11.2" height="11.2" rx="1.6" transform="rotate(45)" fill="rgba(255,255,255,0.34)"/><path d="M0-7.2L1.7-1.7L7.2 0L1.7 1.7L0 7.2L-1.7 1.7L-7.2 0L-1.7-1.7Z" fill="rgba(255,255,255,0.92)"/><circle r="1.4" fill="rgba(0,0,0,0.18)"/></g></svg>',
  // 1: Hex Prism（立体棱镜六边形）
  '<svg viewBox="0 0 24 24" fill="none"><path d="M12 3.2L19.6 7.6V16.4L12 20.8L4.4 16.4V7.6Z" fill="rgba(255,255,255,0.24)"/><path d="M12 3.2L19.6 7.6L12 12L4.4 7.6Z" fill="rgba(255,255,255,0.92)"/><path d="M12 12L19.6 7.6V16.4L12 20.8Z" fill="rgba(255,255,255,0.52)"/><path d="M12 12L4.4 7.6V16.4L12 20.8Z" fill="rgba(255,255,255,0.74)"/></svg>',
  // 2: Compass Star（星盘菱芒）
  '<svg viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="7.4" fill="rgba(255,255,255,0.18)" stroke="rgba(255,255,255,0.55)" stroke-width="1.2"/><path d="M12 4.2L14.2 9.8L19.8 12L14.2 14.2L12 19.8L9.8 14.2L4.2 12L9.8 9.8Z" fill="rgba(255,255,255,0.94)"/><circle cx="12" cy="12" r="2" fill="rgba(255,255,255,0.95)" stroke="rgba(0,0,0,0.16)" stroke-width="1"/></svg>',
  // 3: Orbit Rings（交叠轨道核）
  '<svg viewBox="0 0 24 24" fill="none"><g transform="translate(12 12)"><ellipse rx="8.2" ry="3.4" transform="rotate(-32)" stroke="rgba(255,255,255,0.88)" stroke-width="1.6"/><ellipse rx="8.2" ry="3.4" transform="rotate(32)" stroke="rgba(255,255,255,0.52)" stroke-width="1.6"/><circle r="2.7" fill="rgba(255,255,255,0.95)"/></g></svg>',
  // 4: Diamond Lattice（菱格晶体）
  '<svg viewBox="0 0 24 24" fill="none"><path d="M12 4L16 8L12 12L8 8Z" fill="rgba(255,255,255,0.95)"/><path d="M7.6 8.4L11.6 12.4L7.6 16.4L3.6 12.4Z" fill="rgba(255,255,255,0.62)"/><path d="M16.4 8.4L20.4 12.4L16.4 16.4L12.4 12.4Z" fill="rgba(255,255,255,0.62)"/><path d="M12 12.8L16 16.8L12 20.8L8 16.8Z" fill="rgba(255,255,255,0.34)"/></svg>',
  // 5: Lotus Crest（对称莲花几何）
  '<svg viewBox="0 0 24 24" fill="none"><path d="M12 4.2C14.8 7.4 15.2 11.4 12 15.2C8.8 11.4 9.2 7.4 12 4.2Z" fill="rgba(255,255,255,0.95)"/><path d="M12 15.4C15.6 14.8 18.6 12.2 19.6 8.6C16.2 8.8 13.6 11.2 12 15.4Z" fill="rgba(255,255,255,0.58)"/><path d="M12 15.4C8.4 14.8 5.4 12.2 4.4 8.6C7.8 8.8 10.4 11.2 12 15.4Z" fill="rgba(255,255,255,0.58)"/><path d="M6.6 16.8C8.6 18.6 10.6 19.4 12 19.4C13.4 19.4 15.4 18.6 17.4 16.8C15.2 15.8 13.4 15.4 12 15.4C10.6 15.4 8.8 15.8 6.6 16.8Z" fill="rgba(255,255,255,0.82)"/></svg>',
  // 6: Layered Chevrons（脉冲双折角）
  '<svg viewBox="0 0 24 24" fill="none"><path d="M5.2 12.8L12 6.8L18.8 12.8L16.7 15.1L12 11L7.3 15.1Z" fill="rgba(255,255,255,0.95)"/><path d="M6.8 17L12 12.4L17.2 17L15.4 19L12 16L8.6 19Z" fill="rgba(255,255,255,0.48)"/></svg>',
  // 7: Faceted Shield（切面核心徽章）
  '<svg viewBox="0 0 24 24" fill="none"><path d="M12 3.4L19 6.5V12.2C19 16.4 16 19.4 12 20.8C8 19.4 5 16.4 5 12.2V6.5Z" fill="rgba(255,255,255,0.28)"/><path d="M12 3.4L19 6.5V12.2C19 16.4 16 19.4 12 20.8Z" fill="rgba(255,255,255,0.2)"/><path d="M12 6.8L15.8 10.6L12 17.2L8.2 10.6Z" fill="rgba(255,255,255,0.92)"/><circle cx="12" cy="11.2" r="1.5" fill="rgba(0,0,0,0.18)"/></svg>',
];

function hashStr(str) {
  let h = 2166136261;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return Math.abs(h);
}

function pickHostIcon(h) {
  const label = h?.label || '';
  const hostname = h?.hostname || '';
  const group = h?.group_name || '';
  const s = `${label} ${hostname} ${group}`.toLowerCase();
  const seed = hashStr(`${label}|${hostname}|${group}`);

  if (s.includes('ubuntu') || s.includes('debian')) {
    return { cls: 'badge-coral', svg: HOST_BADGE_EMBLEMS[seed % 2 === 0 ? 0 : 2] };
  }
  if (s.includes('云') || s.includes('cloud') || s.includes('ali') || s.includes('aws') || s.includes('tencent') || s.includes('ctyun')) {
    return { cls: 'badge-amber', svg: HOST_BADGE_EMBLEMS[0] };
  }
  if (s.includes('prod') || s.includes('生产') || s.includes('master')) {
    return { cls: 'badge-rose', svg: HOST_BADGE_EMBLEMS[7] };
  }
  if (s.includes('db') || s.includes('mysql') || s.includes('redis') || s.includes('sql') || s.includes('data')) {
    return { cls: 'badge-emerald', svg: HOST_BADGE_EMBLEMS[1] };
  }
  const palette = HOST_BADGE_PALETTES[seed % HOST_BADGE_PALETTES.length];
  const emblem = HOST_BADGE_EMBLEMS[(seed >> 3) % HOST_BADGE_EMBLEMS.length];
  return { cls: palette, svg: emblem };
}

async function refreshHosts() {
  try {
    const [hosts, groups] = await Promise.all([
      invoke('host_list'),
      invoke('group_list').catch(() => []),
    ]);
    allHosts = hosts;
    allGroups = groups;
    const dl = $('group-datalist');
    if (dl) {
      dl.innerHTML = allGroups.map(g => `<option value="${escapeHtml(g)}"></option>`).join('');
    }
  } catch (err) {
    setStatus(`读取主机簿失败: ${err}`);
    return;
  }
  renderHostsView();
  renderWorkspaceTemplatesSection();
}

$('btn-new-group').addEventListener('click', () => {
  openSubModal(
    '新建分组',
    '<label>分组名称<input id="gr-name" type="text" placeholder="例如：生产环境 / 阿里云"></label>',
    '创建',
    async () => {
      const name = $('gr-name').value.trim();
      if (!name) { showToast('请填写分组名称'); return; }
      try {
        await invoke('group_create', { name });
        closeSubModal();
        showToast(`已创建分组「${name}」`, 'info');
        refreshHosts();
      } catch (err) { showToast(`创建失败: ${err}`); }
    }
  );
  setTimeout(() => $('gr-name')?.focus(), 50);
});

function renderHostsView() {
  const q = $('search-input').value.trim().toLowerCase();
  const groupsEl = $('groups');
  const recentWrap = $('recent-wrap');
  const recentGrid = $('recent-cards');
  const hostGrid = $('host-cards');
  groupsEl.innerHTML = '';
  recentGrid.innerHTML = '';
  hostGrid.innerHTML = '';
  hostGrid.classList.toggle('list-mode', hostViewMode === 'list');

  // 分组卡片（合并显式创建的空分组 + 主机所属分组）
  const groups = new Map();
  for (const g of allGroups) {
    if (g) groups.set(g, []);
  }
  for (const h of allHosts) {
    const g = h.group_name || '默认';
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(h);
  }
  $('groups-meta').textContent = `${groups.size} groups`;
  for (const [g, items] of groups) {
    const card = document.createElement('div');
    card.className = 'group-card' + (activeGroupFilter === g ? ' active' : '');
    const isDefault = g === '默认';
    card.innerHTML =
      '<div class="card-icon-block icon-blue">' +
      '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>' +
      '</div>' +
      '<div class="card-main">' +
      `<h4>${escapeHtml(g)}</h4>` +
      `<p>${items.length} Hosts</p>` +
      '</div>' +
      (isDefault ? '' :
        '<div class="group-actions">' +
        '<button class="group-act-btn act-gr-rename" title="重命名分组">✎</button>' +
        '<button class="group-act-btn danger act-gr-del" title="删除分组">×</button>' +
        '</div>');
    card.addEventListener('click', () => {
      activeGroupFilter = activeGroupFilter === g ? null : g;
      $('btn-clear-filter').hidden = !activeGroupFilter;
      renderHostsView();
    });
    const renBtn = card.querySelector('.act-gr-rename');
    if (renBtn) {
      renBtn.addEventListener('click', e => {
        e.stopPropagation();
        openSubModal(
          `重命名分组 · ${g}`,
          `<label>新分组名称<input id="gr-new-name" type="text" value="${escapeHtml(g)}"></label>`,
          '保存',
          async () => {
            const newName = $('gr-new-name').value.trim();
            if (!newName) { showToast('请填写新分组名称'); return; }
            try {
              await invoke('group_rename', { oldName: g, newName });
              if (activeGroupFilter === g) activeGroupFilter = newName;
              closeSubModal();
              showToast(`已重命名为「${newName}」`, 'info');
              refreshHosts();
            } catch (err) { showToast(`重命名失败: ${err}`); }
          }
        );
        setTimeout(() => $('gr-new-name')?.focus(), 50);
      });
    }
    const delBtn = card.querySelector('.act-gr-del');
    if (delBtn) {
      delBtn.addEventListener('click', async e => {
        e.stopPropagation();
        const tip = items.length ? `\n其下的 ${items.length} 台主机将自动移回「默认」分组。` : '';
        if (!await showConfirm({ title: '删除分组', message: `确定删除分组「${g}」？${tip}`, confirmText: '删除' })) return;
        try {
          await invoke('group_delete', { name: g });
          if (activeGroupFilter === g) { activeGroupFilter = null; $('btn-clear-filter').hidden = true; }
          showToast(`已删除分组「${g}」`, 'info');
          refreshHosts();
        } catch (err) { showToast(`删除失败: ${err}`); }
      });
    }
    groupsEl.appendChild(card);
  }

  // 最近连接
  const recent = allHosts
    .filter(h => h.last_connected_at)
    .sort((a, b) => b.last_connected_at - a.last_connected_at)
    .slice(0, 6);
  recentWrap.hidden = recent.length === 0 || !!activeGroupFilter || !!q;
  $('recent-meta').textContent = `${recent.length} hosts`;
  recent.forEach(h => recentGrid.appendChild(makeHostCard(h, true)));

  // 过滤 + 排序
  let list = allHosts.filter(h => {
    const hm = getHostMeta(h.id);
    if (filterStarredOnly && !hm.starred) return false;
    if (activeGroupFilter && (h.group_name || '默认') !== activeGroupFilter) return false;
    if (q) {
      const text = `${h.label || ''} ${h.hostname} ${h.username} ${h.group_name || ''} ${hm.tag || ''}`.toLowerCase();
      return text.includes(q);
    }
    return true;
  });
  const starCmp = (a, b) => Number(!!getHostMeta(b.id).starred) - Number(!!getHostMeta(a.id).starred);
  if (hostSortMode === 'name') {
    list.sort((a, b) => starCmp(a, b) || (a.label || a.hostname).localeCompare(b.label || b.hostname));
  } else if (hostSortMode === 'recent') {
    list.sort((a, b) => starCmp(a, b) || (b.last_connected_at || 0) - (a.last_connected_at || 0));
  } else {
    list.sort((a, b) => starCmp(a, b) || (a.group_name || '').localeCompare(b.group_name || '') || (a.label || a.hostname).localeCompare(b.label || b.hostname));
  }

  $('host-count').textContent = `${allHosts.length} total`;
  const parts = [];
  if (filterStarredOnly) parts.push('收藏');
  if (activeGroupFilter) parts.push(activeGroupFilter);
  parts.push(`${list.length} hosts`);
  $('hosts-meta').textContent = parts.join(' · ');
  if (!list.length) {
    hostGrid.innerHTML = '<div class="empty-state"><div class="big">⌘</div>没有匹配的主机，点击「New host」或在搜索栏输入地址快速连接</div>';
    return;
  }
  list.forEach(h => hostGrid.appendChild(makeHostCard(h, false)));
}

function selectHostCard(id) {
  selectedHostId = id;
  document.querySelectorAll('.host-card').forEach(el => {
    el.classList.toggle('selected', Number(el.dataset.hostId) === id);
  });
}

function hideHostCtxMenu() {
  const m = document.getElementById('host-ctx-menu');
  if (m) m.hidden = true;
}

function showHostCtxMenu(e, h) {
  e.preventDefault();
  e.stopPropagation();
  selectHostCard(h.id);
  let menu = document.getElementById('host-ctx-menu');
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'host-ctx-menu';
    document.body.appendChild(menu);
  }
  const items = [
    {
      label: 'Quick Connect',
      hint: '↵',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>',
      action: () => connectSavedHost(h),
    },
    {
      label: 'SFTP',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>',
      action: () => { sftpSelectedHostId = h.id; switchView('sftp'); },
    },
    {
      label: getHostMeta(h.id).starred ? '取消收藏' : '星标收藏',
      icon: '★',
      action: () => toggleHostStar(h.id),
    },
    {
      label: '标记环境 / 标签…',
      icon: '●',
      action: () => openHostTagModal(h),
    },
    {
      label: 'Edit Host Details',
      hint: 'E',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>',
      action: () => openModalForEdit(h),
    },
    {
      label: 'Duplicate',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>',
      action: async () => {
        try {
          await invoke('host_duplicate', { id: h.id });
          showToast('已复制主机', 'info');
          refreshHosts();
        } catch (err) { showToast(`复制失败: ${err}`); }
      },
    },
    {
      label: 'Copy Address',
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>',
      action: () => {
        const addr = `${h.username}@${h.hostname}${h.port !== 22 ? ':' + h.port : ''}`;
        navigator.clipboard?.writeText(addr);
        showToast(`已复制 ${addr}`, 'info');
      },
    },
    { sep: true },
    {
      label: 'Remove',
      danger: true,
      icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>',
      action: async () => {
        const name = h.label || `${h.username}@${h.hostname}`;
        if (!await showConfirm({ title: '删除主机', message: `确定删除主机「${name}」？\n保存的凭据将一并移除。`, confirmText: '删除' })) return;
        try {
          await invoke('host_delete', { id: h.id });
          if (selectedHostId === h.id) selectedHostId = null;
          showToast(`已删除「${name}」`, 'info');
          refreshHosts();
        } catch (err) { showToast(`删除失败: ${err}`); }
      },
    },
  ];
  menu.innerHTML = '';
  items.forEach(it => {
    if (it.sep) {
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      menu.appendChild(sep);
      return;
    }
    const b = document.createElement('button');
    b.className = 'ctx-item' + (it.danger ? ' danger' : '');
    b.innerHTML = `<span class="ctx-icon">${it.icon}</span><span>${escapeHtml(it.label)}</span>${it.hint ? `<span class="ctx-hint">${escapeHtml(it.hint)}</span>` : ''}`;
    b.addEventListener('click', ev => {
      ev.stopPropagation();
      hideHostCtxMenu();
      it.action();
    });
    menu.appendChild(b);
  });
  menu.hidden = false;
  // 防溢出定位
  const rect = menu.getBoundingClientRect();
  const x = Math.min(e.clientX, window.innerWidth - rect.width - 8);
  const y = Math.min(e.clientY, window.innerHeight - rect.height - 8);
  menu.style.left = `${Math.max(8, x)}px`;
  menu.style.top = `${Math.max(8, y)}px`;
}

document.addEventListener('click', e => {
  if (!e.target.closest('#host-ctx-menu')) hideHostCtxMenu();
  if (!e.target.closest('.host-card') && !e.target.closest('#host-ctx-menu') && $('home-view').classList.contains('active')) {
    selectHostCard(null);
  }
});

function getHostMeta(hostId) {
  if (hostId == null || !hostMeta || typeof hostMeta !== 'object') return {};
  return hostMeta[String(hostId)] || {};
}

function setHostMeta(hostId, patch) {
  if (hostId == null) return;
  const key = String(hostId);
  const next = { ...(hostMeta[key] || {}), ...patch };
  if (!next.starred) delete next.starred;
  if (!next.tag) { delete next.tag; delete next.color; }
  if (Object.keys(next).length) hostMeta[key] = next;
  else delete hostMeta[key];
  saveSetting('hostMeta', hostMeta);
  sessions.forEach(s => {
    if (s.meta?.kind === 'saved' && s.meta?.host?.id === hostId) applySessionEnvStyle(s);
  });
}

function applySessionEnvStyle(sess) {
  if (!sess || sess.meta?.kind !== 'saved' || !sess.meta?.host?.id) return;
  const hm = getHostMeta(sess.meta.host.id);
  const color = hm.color || '';
  const tag = hm.tag || '';
  if (sess.tabEl) {
    sess.tabEl.classList?.toggle?.('has-env', !!color);
    if (sess.tabEl.style?.setProperty) {
      if (color) sess.tabEl.style.setProperty('--env-color', color);
      else sess.tabEl.style.removeProperty('--env-color');
    }
    sess.tabEl.title = `${tag ? `[${tag}] ` : ''}${sess.name}（右键重命名，双击复制会话）`;
  }
  const badge = sess.holder?.querySelector?.('.pane-badge');
  if (badge && badge.style?.setProperty) {
    if (color) badge.style.setProperty('--env-color', color);
    else badge.style.removeProperty('--env-color');
    badge.style.borderColor = color || '';
  }
}

function toggleHostStar(hostId) {
  const cur = getHostMeta(hostId);
  setHostMeta(hostId, { starred: !cur.starred });
  renderHostsView();
}

function openHostTagModal(h) {
  const cur = getHostMeta(h.id);
  const presets = [
    ['生产', '#ef4444'],
    ['预发', '#f59e0b'],
    ['测试', '#3b82f6'],
    ['开发', '#22c55e'],
  ];
  openSubModal(
    `环境标签 · ${h.label || h.hostname}`,
    `<div class="env-preset-row">` +
    presets.map(([t, c]) => `<button type="button" class="env-swatch-btn" data-tag="${t}" data-color="${c}"><span class="env-dot" style="background:${c}"></span>${t}</button>`).join('') +
    `<button type="button" class="env-swatch-btn" data-tag="" data-color="">清除标签</button>` +
    `</div>` +
    `<label>标签文字<input id="env-tag-input" type="text" maxlength="12" placeholder="如：生产 / 核心库" value="${escapeHtml(cur.tag || '')}"></label>` +
    `<label>标识颜色<input id="env-color-input" type="color" value="${escapeHtml(cur.color || '#ef4444')}"></label>`,
    '保存',
    () => {
      const tag = ($('env-tag-input')?.value || '').trim();
      const color = tag ? ($('env-color-input')?.value || '#ef4444') : '';
      setHostMeta(h.id, { tag, color });
      closeSubModal();
      renderHostsView();
      showToast(tag ? `已标记「${tag}」` : '已清除环境标签', 'info');
    }
  );
  setTimeout(() => {
    document.querySelectorAll('.env-swatch-btn').forEach(btn => {
      btn.addEventListener('click', () => {
        if ($('env-tag-input')) $('env-tag-input').value = btn.dataset.tag || '';
        if ($('env-color-input') && btn.dataset.color) $('env-color-input').value = btn.dataset.color;
      });
    });
    $('env-tag-input')?.focus();
  }, 30);
}

function makeHostCard(h, isRecent) {
  const card = document.createElement('div');
  const hm = getHostMeta(h.id);
  card.className = 'host-card' + (selectedHostId === h.id ? ' selected' : '') + (hm.color ? ' has-env' : '') + (hm.starred ? ' is-starred' : '');
  if (hm.color && card.style?.setProperty) card.style.setProperty('--env-color', hm.color);
  card.dataset.hostId = String(h.id);
  const ic = pickHostIcon(h);
  const when = isRecent && h.last_connected_at ? `<div class="connect-when">✓ ${timeAgo(h.last_connected_at)}连接</div>` : '';
  const tagHtml = hm.tag ? `<span class="env-tag-pill" style="--env-color:${escapeHtml(hm.color || '#ef4444')}">${escapeHtml(hm.tag)}</span>` : '';
  card.innerHTML =
    `<div class="card-icon-block ${ic.cls}">${ic.svg}</div>` +
    '<div class="card-main">' +
    `<h3>${escapeHtml(h.label || h.hostname)}${tagHtml}</h3>` +
    `<p>ssh, ${escapeHtml(h.username)}${h.port !== 22 ? ':' + h.port : ''}${h.auth_type === 'key' ? ' · key' : h.auth_type === 'agent' ? ' · agent' : h.auth_type === 'keyboard_interactive' ? ' · mfa' : ''}${h.forward_agent ? ' · -A' : ''}${h.tmux_session ? ` · tmux:${escapeHtml(h.tmux_session)}` : ''}</p>` +
    when +
    '</div>' +
    '<div class="card-actions">' +
    `<button class="card-star-btn act-star${hm.starred ? ' starred' : ''}" title="${hm.starred ? '取消收藏' : '星标收藏'}">${hm.starred ? '★' : '☆'}</button>` +
    '<button class="card-edit-btn act-edit" title="编辑主机 (E)"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg></button>' +
    '</div>';

  // 单击选中，双击连接，右键菜单
  card.addEventListener('click', e => {
    e.stopPropagation();
    hideHostCtxMenu();
    selectHostCard(h.id);
  });
  card.addEventListener('dblclick', e => {
    e.stopPropagation();
    hideHostCtxMenu();
    selectHostCard(h.id);
    connectSavedHost(h);
  });
  card.addEventListener('contextmenu', e => showHostCtxMenu(e, h));
  card.querySelector('.act-star')?.addEventListener('click', e => {
    e.stopPropagation();
    toggleHostStar(h.id);
  });
  card.querySelector('.act-edit').addEventListener('click', e => {
    e.stopPropagation();
    hideHostCtxMenu();
    selectHostCard(h.id);
    openModalForEdit(h);
  });
  return card;
}

$('btn-filter-starred')?.addEventListener('click', () => {
  filterStarredOnly = !filterStarredOnly;
  $('btn-filter-starred')?.classList.toggle('active', filterStarredOnly);
  renderHostsView();
});

$('btn-clear-filter').addEventListener('click', () => {
  activeGroupFilter = null;
  $('btn-clear-filter').hidden = true;
  renderHostsView();
  renderWorkspaceTemplatesSection();
});
$('host-sort').addEventListener('change', e => { hostSortMode = e.target.value; renderHostsView(); });
$('btn-view-grid').addEventListener('click', () => {
  hostViewMode = 'grid';
  $('btn-view-grid').classList.add('active');
  $('btn-view-list').classList.remove('active');
  renderHostsView();
  renderWorkspaceTemplatesSection();
});
$('btn-view-list').addEventListener('click', () => {
  hostViewMode = 'list';
  $('btn-view-list').classList.add('active');
  $('btn-view-grid').classList.remove('active');
  renderHostsView();
  renderWorkspaceTemplatesSection();
});

/* ================= 主机弹窗 ================= */
let editingHostId = null;

function showModalError(msg, isHint) {
  let el = $('modal-error');
  if (!el) {
    el = document.createElement('div');
    el.id = 'modal-error';
    el.style.cssText = 'color:#f87171;font-size:12px;margin-top:8px;white-space:pre-wrap';
    $('host-modal').insertBefore(el, $('host-modal').querySelector('.modal-actions'));
  }
  el.textContent = msg;
  el.style.color = isHint ? '#93c5fd' : '#f87171';
}
function clearModalError() { const el = $('modal-error'); if (el) el.textContent = ''; }

function showModal(title, isEdit) {
  $('modal-title').textContent = title;
  $('modal-save').textContent = isEdit ? '保存修改' : '保存';
  $('modal-overlay').hidden = false;
  setTimeout(() => {
    if (!$('f-host').value) $('f-host').focus();
    else $('f-password').focus();
  }, 60);
}
function hideModal() { $('modal-overlay').hidden = true; clearModalError(); }

function normalizeAuthType(raw) {
  if (raw === 'key' || raw === 'agent' || raw === 'keyboard_interactive') return raw;
  return 'password';
}

function populateJumpHostSelect(excludeId, selectedId) {
  const sel = $('f-jump-host');
  if (!sel) return;
  const opts = ['<option value="">直连（不使用跳板机）</option>'];
  allHosts.forEach(h => {
    if (excludeId != null && h.id === excludeId) return;
    const label = h.label || `${h.username}@${h.hostname}`;
    const selected = selectedId != null && h.id === selectedId ? ' selected' : '';
    opts.push(`<option value="${h.id}"${selected}>${escapeHtml(label)} (${escapeHtml(h.hostname)}:${h.port})</option>`);
  });
  if (selectedId != null && !allHosts.some(h => h.id === selectedId && h.id !== excludeId)) {
    opts.push(`<option value="${selectedId}" selected>跳板机 #${selectedId} 不可用，请重新选择</option>`);
  }
  sel.innerHTML = opts.join('');
}

function syncAuthRows(auth) {
  if ($('f-password-row')) $('f-password-row').hidden = auth !== 'password';
  if ($('f-key-row')) $('f-key-row').hidden = auth !== 'key';
  if ($('f-agent-row')) $('f-agent-row').hidden = auth !== 'agent';
  if ($('f-ki-row')) $('f-ki-row').hidden = auth !== 'keyboard_interactive';
  if (auth === 'agent') probeAgentUI();
}

async function probeAgentUI() {
  const el = $('f-agent-status');
  if (!el) return;
  el.style.color = 'var(--text-muted)';
  el.textContent = '正在探测本机 SSH Agent…';
  try {
    const st = await invoke('ssh_agent_status');
    if (st.available) {
      el.style.color = st.keys?.length ? '#34d399' : '#fbbf24';
      const detail = st.keys?.length
        ? st.keys.slice(0, 3).map(k => `${k.algorithm}${k.comment ? ` (${k.comment})` : ''}`).join(' · ')
        : '未加载密钥，请先运行 ssh-add';
      el.textContent = `● ${st.source} · ${st.keys?.length || 0} 把密钥 — ${detail}`;
    } else {
      el.style.color = '#f87171';
      el.textContent = st.error || '未检测到运行中的 SSH Agent';
    }
  } catch (err) {
    el.style.color = '#f87171';
    el.textContent = `探测失败: ${err}`;
  }
}

function openModalForNew() {
  editingHostId = null;
  ['f-label', 'f-group', 'f-host', 'f-username', 'f-password', 'f-keypath'].forEach(id => $(id).value = '');
  $('f-port').value = '22';
  populateJumpHostSelect(null, null);
  if ($('f-forward-agent')) $('f-forward-agent').checked = false;
  if ($('f-tmux-session')) $('f-tmux-session').value = '';
  document.querySelector('input[name=f-auth][value=password]').checked = true;
  syncAuthRows('password');
  clearModalError();
  showModal('新建主机', false);
}

function openModalForConnect(h, hint) {
  if (!$('modal-overlay').hidden && editingHostId === h.id) return;
  editingHostId = h.id;
  $('f-label').value = h.label || '';
  $('f-group').value = h.group_name || '默认';
  $('f-host').value = h.hostname;
  $('f-port').value = h.port;
  $('f-username').value = h.username;
  $('f-password').value = '';
  $('f-keypath').value = h.key_path || '';
  populateJumpHostSelect(h.id, h.jump_host_id || null);
  if ($('f-forward-agent')) $('f-forward-agent').checked = !!h.forward_agent;
  if ($('f-tmux-session')) $('f-tmux-session').value = h.tmux_session || '';
  const auth = normalizeAuthType(h.auth_type);
  document.querySelector(`input[name=f-auth][value=${auth}]`).checked = true;
  syncAuthRows(auth);
  clearModalError();
  $('modal-title').textContent = `连接 · ${h.label || h.username + '@' + h.hostname}`;
  $('modal-save').textContent = '保存';
  $('modal-overlay').hidden = false;
  if (hint) showModalError(hint, true);
  setTimeout(() => $('f-password').focus(), 60);
}

function openModalForEdit(h) {
  editingHostId = h.id;
  $('f-label').value = h.label || '';
  $('f-group').value = h.group_name || '默认';
  $('f-host').value = h.hostname;
  $('f-port').value = h.port;
  $('f-username').value = h.username;
  $('f-password').value = '';
  $('f-keypath').value = h.key_path || '';
  populateJumpHostSelect(h.id, h.jump_host_id || null);
  if ($('f-forward-agent')) $('f-forward-agent').checked = !!h.forward_agent;
  if ($('f-tmux-session')) $('f-tmux-session').value = h.tmux_session || '';
  const auth = normalizeAuthType(h.auth_type);
  document.querySelector(`input[name=f-auth][value=${auth}]`).checked = true;
  syncAuthRows(auth);
  clearModalError();
  showModal(`编辑主机${h.label ? ' · ' + h.label : ''}`, true);
}

function openModalForQuick(user, host, port) {
  editingHostId = null;
  ['f-label', 'f-group', 'f-password', 'f-keypath'].forEach(id => $(id).value = '');
  $('f-host').value = host || '';
  $('f-username').value = user || '';
  $('f-port').value = port || '22';
  populateJumpHostSelect(null, null);
  if ($('f-forward-agent')) $('f-forward-agent').checked = false;
  if ($('f-tmux-session')) $('f-tmux-session').value = '';
  document.querySelector('input[name=f-auth][value=password]').checked = true;
  syncAuthRows('password');
  clearModalError();
  showModal('快速连接', false);
}

document.querySelectorAll('input[name=f-auth]').forEach(radio => {
  radio.addEventListener('change', () => {
    if (radio.checked) syncAuthRows(radio.value);
  });
});

function readModalInput() {
  const authType = document.querySelector('input[name=f-auth]:checked').value;
  return {
    id: editingHostId,
    label: $('f-label').value.trim(),
    group_name: $('f-group').value.trim() || '默认',
    hostname: $('f-host').value.trim(),
    port: parseInt($('f-port').value, 10) || 22,
    username: $('f-username').value.trim() || 'root',
    auth_type: authType,
    key_path: authType === 'key' ? $('f-keypath').value.trim() : null,
    jump_host_id: $('f-jump-host')?.value ? parseInt($('f-jump-host').value, 10) : null,
    forward_agent: !!$('f-forward-agent')?.checked,
    tmux_session: $('f-tmux-session')?.value?.trim() || null,
    secret: $('f-password').value || null,
  };
}

let connectInFlight = false;
$('modal-connect').addEventListener('click', async () => {
  if (connectInFlight) return;
  connectInFlight = true;
  try { await doModalConnect(); } finally { connectInFlight = false; }
});

async function doModalConnect() {
  const hostname = $('f-host').value.trim();
  const username = $('f-username').value.trim() || 'root';
  const typedPassword = $('f-password').value;
  const authType = document.querySelector('input[name=f-auth]:checked').value;
  if (!hostname) { showModalError('请填写主机地址'); $('f-host').focus(); return; }
  clearModalError();

  if (editingHostId != null) {
    const input = readModalInput();
    if (!input.label) input.label = `${username}@${hostname}`;
    try {
      const needSecret = authType === 'password' && !typedPassword && !(await invoke('host_has_secret', { hostId: editingHostId }));
      if (needSecret) {
        showModalError('请输入密码（保存后下次免输）');
        $('f-password').focus();
        return;
      }
      await invoke('host_save', { input });
      if (typedPassword) await invoke('host_set_secret', { hostId: editingHostId, secret: typedPassword });
      const hosts = await invoke('host_list');
      const h = hosts.find(x => x.id === editingHostId);
      if (!h) { showModalError('主机不存在'); return; }
      await connectSavedHost(h);
    } catch (err) {
      showModalError('保存失败: ' + String(err).split('\n')[0]);
    }
  } else if (authType === 'password' && !typedPassword) {
    showModalError('请填写密码，或改用私钥 / SSH Agent / 交互 MFA 认证');
    $('f-password').focus();
  } else {
    const auth = authType === 'password'
      ? { type: 'password', password: typedPassword }
      : authType === 'agent'
        ? { type: 'agent' }
        : authType === 'keyboard_interactive'
          ? { type: 'keyboard_interactive' }
          : { type: 'key', key_path: $('f-keypath').value.trim() };
    const port = parseInt($('f-port').value, 10) || 22;
    const modalInput = readModalInput();
    const jumpHostId = modalInput.jump_host_id;
    const forwardAgent = modalInput.forward_agent;
    const tmuxSession = modalInput.tmux_session;
    await establishConnect(
      connId => invoke('ssh_connect', { host: hostname, port, username, auth, jumpHostId, forwardAgent, tmuxSession, connId }),
      `${username}@${hostname}`,
      { kind: 'quick', host: hostname, port, username, auth, jumpHostId, forwardAgent, tmuxSession },
      {
        subtitle: `SSH ${username}@${hostname}:${port}`,
        icon: pickHostIcon({ label: hostname, hostname }),
      }
    );
  }
}

$('modal-save').addEventListener('click', async () => {
  const input = readModalInput();
  if (!input.hostname) { showModalError('请填写主机地址'); $('f-host').focus(); return; }
  if (!input.label) input.label = `${input.username}@${input.hostname}`;
  if (!editingHostId && !input.secret && input.auth_type === 'password') {
    showModalError('新增主机请填写密码，或改用私钥 / SSH Agent / 交互 MFA');
    return;
  }
  try {
    const savedId = await invoke('host_save', { input });
    if (input.secret) await invoke('host_set_secret', { hostId: savedId, secret: input.secret });
    hideModal();
    editingHostId = null;
    showToast(`已保存「${input.label}」`, 'info');
    refreshHosts();
    switchView('hosts');
  } catch (err) {
    showModalError(String(err));
  }
});

$('modal-cancel').addEventListener('click', hideModal);
$('modal-overlay').addEventListener('mousedown', e => { if (e.target === $('modal-overlay')) hideModal(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape') {
    hideHostCtxMenu();
    if ($('palette-overlay') && !$('palette-overlay').hidden) { closeQuickPalette(); return; }
    if ($('ops-modal-overlay') && !$('ops-modal-overlay').hidden) { closeOpsPanel(); return; }
    if ($('editor-modal-overlay') && !$('editor-modal-overlay').hidden) { closeRemoteEditor(); return; }
    if ($('cmd-history-popup') && !$('cmd-history-popup').hidden) { closeCmdHistoryPopup(); return; }
    if (!$('sub-modal-overlay').hidden) closeSubModal();
    else if (!$('modal-overlay').hidden) hideModal();
  }
  // Hosts 页面选中卡片时：Enter 快速连接，E 编辑主机
  if (
    $('home-view').classList.contains('active') &&
    $('modal-overlay').hidden &&
    $('sub-modal-overlay').hidden &&
    selectedHostId != null &&
    !e.ctrlKey && !e.altKey && !e.metaKey &&
    !['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)
  ) {
    const h = allHosts.find(x => x.id === selectedHostId);
    if (!h) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      connectSavedHost(h);
    } else if (e.key.toLowerCase() === 'e') {
      e.preventDefault();
      openModalForEdit(h);
    }
  }
});
$('f-password').addEventListener('keydown', e => { if (e.key === 'Enter') $('modal-connect').click(); });

$('btn-new-host').addEventListener('click', openModalForNew);

function hidePlusHostMenu() {
  const m = document.getElementById('plus-host-menu');
  if (m) m.hidden = true;
}

async function openPlusHostMenu() {
  let menu = document.getElementById('plus-host-menu');
  if (menu && !menu.hidden) {
    hidePlusHostMenu();
    return;
  }
  if (!allHosts.length) {
    try { allHosts = await invoke('host_list'); } catch (e) {}
  }
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'plus-host-menu';
    menu.innerHTML =
      '<input id="plus-host-search" type="text" placeholder="搜索已保存主机…">' +
      '<div id="plus-host-list"></div>' +
      '<div class="ctx-sep"></div>' +
      '<button id="plus-open-local" class="ctx-item"><span class="ctx-icon">›_</span><span>Local Terminal</span></button>' +
      '<button id="plus-open-new" class="ctx-item"><span class="ctx-icon">＋</span><span>新建主机 / 快速连接</span></button>';
    document.body.appendChild(menu);
    menu.querySelector('#plus-open-local').addEventListener('click', () => {
      hidePlusHostMenu();
      const shell = appSettings.localShell || runtimePlatform.default_shell;
      establishConnect(() => invoke('local_cmd_open', { shell }), localShellLabel(shell), { kind: 'local', shell }, { skipOverlay: true });
    });
    menu.querySelector('#plus-open-new').addEventListener('click', () => {
      hidePlusHostMenu();
      openModalForNew();
    });
    menu.querySelector('#plus-host-search').addEventListener('input', () => renderPlusHostList());
    menu.querySelector('#plus-host-search').addEventListener('keydown', e => {
      if (e.key === 'Escape') hidePlusHostMenu();
    });
  }
  const search = menu.querySelector('#plus-host-search');
  search.value = '';
  renderPlusHostList();

  const btnRect = $('btn-new-host-top').getBoundingClientRect();
  menu.hidden = false;
  menu.style.left = `${Math.max(8, Math.min(btnRect.left, window.innerWidth - 268))}px`;
  menu.style.top = `${btnRect.bottom + 4}px`;
  setTimeout(() => search.focus(), 20);
}

function renderPlusHostList() {
  const menu = document.getElementById('plus-host-menu');
  if (!menu) return;
  const q = (menu.querySelector('#plus-host-search').value || '').trim().toLowerCase();
  const listEl = menu.querySelector('#plus-host-list');
  listEl.innerHTML = '';
  const filtered = allHosts.filter(h =>
    !q || `${h.label || ''} ${h.hostname} ${h.username} ${h.group_name || ''}`.toLowerCase().includes(q)
  );
  if (!filtered.length) {
    listEl.innerHTML = '<div style="padding:10px;text-align:center;font-size:11.5px;color:var(--text-muted)">暂无匹配主机</div>';
    return;
  }
  filtered.forEach(h => {
    const ic = pickHostIcon(h);
    const b = document.createElement('button');
    b.className = 'ctx-item';
    b.innerHTML =
      `<span class="card-icon-block mini ${ic.cls}">${ic.svg}</span>` +
      `<span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${escapeHtml(h.label || h.hostname)}</span>` +
      `<span class="plus-item-sub">${escapeHtml(h.username)}@${escapeHtml(h.hostname)}</span>`;
    b.addEventListener('click', () => {
      hidePlusHostMenu();
      connectSavedHost(h);
    });
    listEl.appendChild(b);
  });
}

$('btn-new-host-top').addEventListener('click', e => {
  e.stopPropagation();
  openPlusHostMenu();
});
document.addEventListener('click', e => {
  if (!e.target.closest('#plus-host-menu') && !e.target.closest('#btn-new-host-top')) {
    hidePlusHostMenu();
  }
});

$('btn-search-connect').addEventListener('click', () => {
  const val = $('search-input').value.trim();
  if (!val) { openModalForNew(); return; }
  if (val.includes('@')) {
    const at = val.indexOf('@');
    const user = val.substring(0, at);
    const rest = val.substring(at + 1);
    const m = rest.match(/:(\d+)$/);
    openModalForQuick(user, m ? rest.slice(0, -m[0].length) : rest, m ? m[1] : '22');
  } else {
    openModalForQuick('', val, '22');
  }
});
$('search-input').addEventListener('keydown', e => { if (e.key === 'Enter') $('btn-search-connect').click(); });
$('search-input').addEventListener('input', renderHostsView);

/* ================= SFTP 实时传输队列（进度条 / 速度 / 取消） ================= */
const sftpTransfers = new Map(); // id -> { id, dir, name, done, total, state, startMs }
let sftpXferSeq = 0;

function newSftpTransferId(dir, name, total = 0) {
  const id = `xf-${Date.now()}-${++sftpXferSeq}`;
  sftpTransfers.set(id, { id, dir, name, done: 0, total, state: 'running', startMs: Date.now() });
  renderSftpTransferCard();
  return id;
}

function updateSftpTransfer(id, patch) {
  const item = sftpTransfers.get(id);
  if (!item) return;
  Object.assign(item, patch);
  renderSftpTransferCard();
}

function renderSftpTransferCard() {
  const card = $('sftp-xfer-card');
  const list = $('xfer-list');
  if (!card || !list) return;
  if (!sftpTransfers.size) { card.hidden = true; return; }
  card.hidden = false;
  const activeCount = [...sftpTransfers.values()].filter(t => t.state === 'running').length;
  if ($('xfer-title')) $('xfer-title').textContent = activeCount ? `SFTP 传输中 (${activeCount})` : 'SFTP 传输队列';
  list.innerHTML = '';
  [...sftpTransfers.values()].reverse().slice(0, 8).forEach(t => {
    const pct = t.total > 0 ? Math.min(100, Math.round((t.done / t.total) * 100)) : (t.state === 'done' ? 100 : 0);
    const elapsed = Math.max(0.2, (Date.now() - t.startMs) / 1000);
    const rate = t.done > 0 ? `${fmtRate(t.done / elapsed)}` : '';
    const stateLabel = t.state === 'running' ? `${pct}%` : t.state === 'done' ? '已完成' : t.state === 'cancelled' ? '已取消' : '失败';
    const row = document.createElement('div');
    row.className = 'xfer-row';
    row.innerHTML =
      `<div class="xfer-row-top">` +
      `<span class="pill ${t.state === 'done' ? 'ok' : t.state === 'error' ? 'warn' : 'info'}">${t.dir === 'up' ? '↑' : '↓'}</span>` +
      `<span class="xfer-name" title="${escapeHtml(t.name)}">${escapeHtml(t.name)}</span>` +
      `<button type="button" class="icon-btn xfer-act" title="${t.state === 'running' ? '取消传输' : '移除'}">×</button>` +
      `</div>` +
      `<div class="xfer-track"><div class="xfer-fill${t.state === 'error' || t.state === 'cancelled' ? ' error' : ''}" style="width:${pct}%"></div></div>` +
      `<div class="xfer-meta mono"><span>${formatBytes(t.done)}${t.total ? ' / ' + formatBytes(t.total) : ''}</span><span>${t.state === 'running' && rate ? rate + ' · ' : ''}${stateLabel}</span></div>`;
    row.querySelector('.xfer-act')?.addEventListener('click', () => {
      if (t.state === 'running') {
        invoke('sftp_cancel_transfer', { transferId: t.id }).catch(() => {});
        updateSftpTransfer(t.id, { state: 'cancelled' });
      } else {
        sftpTransfers.delete(t.id);
        renderSftpTransferCard();
      }
    });
    list.appendChild(row);
  });
}

$('xfer-clear-btn')?.addEventListener('click', () => {
  for (const [id, t] of [...sftpTransfers.entries()]) {
    if (t.state !== 'running') sftpTransfers.delete(id);
  }
  renderSftpTransferCard();
});

listen('sftp-progress', ev => {
  const p = ev.payload;
  if (!p?.id) return;
  const patch = { state: p.state || 'running' };
  if (typeof p.done === 'number') patch.done = p.done;
  if (typeof p.total === 'number' && p.total > 0) patch.total = p.total;
  updateSftpTransfer(p.id, patch);
});

/* ================= SFTP 文件浏览 ================= */
let sftpSelectedHostId = null;
let sftpRevision = 0;
let sftpDirectory = null;

function invalidateSftp() {
  sftpDirectory = null;
  return ++sftpRevision;
}

function currentDirectory(dir) {
  return !!dir && dir === sftpDirectory &&
    dir.hostId === Number($('sftp-host-select').value) && dir.path === $('sftp-path').value;
}

async function prepareSftpHosts() {
  const revision = invalidateSftp();
  if (!allHosts.length) {
    try { allHosts = await invoke('host_list'); } catch (e) {}
  }
  if (revision !== sftpRevision) return;
  const sel = $('sftp-host-select');
  const oldHostId = Number(sel.value);
  sel.innerHTML = '';
  if (!allHosts.length) {
    sel.innerHTML = '<option value="">暂无主机</option>';
    $('sftp-tbody').innerHTML = '<tr><td colspan="5" style="text-align:center;color:#6b7690;padding:28px">请先在 Hosts 中添加主机</td></tr>';
    return;
  }
  allHosts.forEach(h => {
    const opt = document.createElement('option');
    opt.value = h.id;
    opt.textContent = `${h.label || h.hostname} (${h.username}@${h.hostname})`;
    sel.appendChild(opt);
  });
  if (sftpSelectedHostId && allHosts.some(h => h.id === sftpSelectedHostId)) {
    sel.value = sftpSelectedHostId;
  } else {
    sftpSelectedHostId = allHosts[0].id;
    sel.value = sftpSelectedHostId;
  }
  await sftpLoadDir(oldHostId === sftpSelectedHostId ? $('sftp-path').value : '/');
}

function formatBytes(n) {
  if (!n || n < 1024) return `${n || 0} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1048576).toFixed(1)} MB`;
  return `${(n / 1073741824).toFixed(2)} GB`;
}

async function sftpLoadDir(dir) {
  const revision = invalidateSftp();
  const hostId = parseInt($('sftp-host-select').value, 10);
  if (!hostId) return;
  sftpSelectedHostId = hostId;
  const target = dir || '/';
  const pending = () => revision === sftpRevision && Number($('sftp-host-select').value) === hostId;
  $('sftp-path').value = target;
  $('sftp-status').textContent = `正在通过 SFTP 读取 ${target} …`;
  const tbody = $('sftp-tbody');
  tbody.innerHTML = '';
  try {
    const res = await invoke('sftp_list', { hostId, path: target });
    if (!pending()) return;
    const resolved = res.path || target;
    const entries = res.entries || [];
    const listing = { hostId, path: resolved, names: new Set(entries.map(e => e.name)) };
    sftpDirectory = listing;
    const current = () => currentDirectory(listing);
    $('sftp-path').value = resolved;
    $('sftp-status').textContent = `共 ${entries.length} 项（russh-sftp 协议，支持拖拽文件上传）`;
    if (!entries.length) {
      tbody.innerHTML = '<tr><td colspan="5" style="text-align:center;color:#6b7690;padding:24px">目录为空（可直接拖入文件上传）</td></tr>';
      return;
    }
    entries.forEach(en => {
      const fullPath = (resolved === '/' ? '' : resolved.replace(/\/+$/, '')) + '/' + en.name;
      const tr = document.createElement('tr');
      tr.addEventListener('click', e => {
        if (current()) return;
        e.stopImmediatePropagation();
        showToast('目录已变化，请刷新后重试');
      }, true);
      tr.innerHTML =
        `<td><span class="${en.is_dir ? 'sftp-name-dir' : 'sftp-name-file'}">${en.is_dir ? '📁 ' : '📄 '}${escapeHtml(en.name)}</span></td>` +
        `<td class="mono">${escapeHtml(en.perm)}</td>` +
        `<td class="mono">${en.is_dir ? '-' : formatBytes(en.size)}</td>` +
        `<td class="mono">${en.mtime ? formatTime(en.mtime) : '-'}</td>` +
        `<td style="white-space:nowrap">` +
        (en.is_dir ? '' : '<button class="card-btn act-edit" style="margin-right:4px">编辑</button><button class="card-btn act-dl" style="margin-right:4px">下载</button>') +
        '<button class="card-btn act-chmod" style="margin-right:4px">权限</button>' +
        '<button class="card-btn act-rn" style="margin-right:4px">重命名</button>' +
        '<button class="card-btn danger act-rm">删除</button>' +
        `</td>`;
      const nameEl = tr.querySelector('span');
      if (en.is_dir) {
        nameEl.addEventListener('click', () => sftpLoadDir(fullPath));
      } else {
        const hostLabel = $('sftp-host-select').selectedOptions[0]?.textContent || '';
        nameEl.addEventListener('click', () => sftpPreviewFile(hostId, fullPath, en.name));
        tr.addEventListener('dblclick', e => {
          if (e.target.closest?.('button')) return;
          openRemoteEditor({ hostId, hostLabel, path: fullPath });
        });
        tr.querySelector('.act-edit')?.addEventListener('click', () => openRemoteEditor({ hostId, hostLabel, path: fullPath }));
        tr.querySelector('.act-dl')?.addEventListener('click', async () => {
          const transferId = newSftpTransferId('down', en.name, en.size || 0);
          showToast(`正在下载 ${en.name} …`, 'info');
          try {
            const dl = await invoke('sftp_download', { hostId, remotePath: fullPath, filename: en.name, transferId });
            updateSftpTransfer(transferId, { state: 'done', done: dl.bytes, total: dl.bytes });
            showToast(`已下载：${dl.path} (${formatBytes(dl.bytes)})`, 'info');
          } catch (err) {
            updateSftpTransfer(transferId, { state: String(err).includes('取消') ? 'cancelled' : 'error' });
            showToast(`下载失败: ${err}`);
          }
        });
      }
      tr.querySelector('.act-chmod')?.addEventListener('click', () => {
        if (!current()) return;
        openChmodModal({
          hostId,
          path: fullPath,
          name: en.name,
          perm: en.perm,
          onDone: () => { if (current()) sftpLoadDir(resolved); },
        });
      });
      tr.querySelector('.act-rn')?.addEventListener('click', () => {
        openSubModal(
          `重命名 · ${en.name}`,
          `<label>新名称<input id="sm-rename" type="text"></label>`,
          '重命名',
          async () => {
            if (!current()) return closeSubModal();
            const nextName = $('sm-rename')?.value;
            if (!nextName || nextName === en.name) { closeSubModal(); return; }
            if (nextName === '.' || nextName === '..' || nextName.includes('/') || nextName.includes('\\')) {
              showToast('名称不能包含 / 或 \\');
              return;
            }
            const newPath = (resolved === '/' ? '' : resolved.replace(/\/+$/, '')) + '/' + nextName;
            try {
              await invoke('sftp_rename', { hostId, oldPath: fullPath, newPath });
              closeSubModal();
              showToast('已重命名', 'info');
              if (current()) sftpLoadDir(resolved);
            } catch (err) { showToast(`重命名失败: ${err}`); }
          }
        );
        $('sm-rename').value = en.name;
      });
      tr.querySelector('.act-rm').addEventListener('click', async () => {
        if (!await showConfirm({ title: en.is_dir ? '删除目录' : '删除文件', message: `确定从 ${$('sftp-host-select').selectedOptions[0].textContent} 删除以下路径？\n${JSON.stringify(fullPath)}`, confirmText: '删除' })) return;
        if (!current()) return;
        try {
          await invoke('sftp_remove', { hostId, path: fullPath, isDir: !!en.is_dir });
          showToast('已删除', 'info');
          if (current()) sftpLoadDir(resolved);
        } catch (err) { showToast(`删除失败: ${err}`); }
      });
      tbody.appendChild(tr);
    });
  } catch (err) {
    if (!pending()) return;
    sftpDirectory = null;
    $('sftp-status').textContent = `读取失败: ${err}`;
    tbody.innerHTML = `<tr><td colspan="5" style="color:#f87171;padding:18px">${escapeHtml(err)}</td></tr>`;
  }
}

async function sftpPreviewFile(hostId, fullPath, name) {
  openSubModal(`预览 · ${name}`, '<div style="color:#8c96ad;font-size:12px">正在通过 SFTP 读取前 64KB …</div>', null, null);
  const preview = $('sub-modal-body').firstElementChild;
  try {
    const out = await invoke('sftp_read_preview', { hostId, path: fullPath });
    if (!preview.isConnected) return;
    $('sub-modal-body').innerHTML = `<textarea readonly style="width:100%;min-height:260px">${escapeHtml(out)}</textarea>`;
  } catch (err) {
    if (!preview.isConnected) return;
    $('sub-modal-body').innerHTML = `<div style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

async function sftpUploadBrowserFiles(fileList, dir = sftpDirectory) {
  if (!fileList?.length) return;
  if (!currentDirectory(dir)) return showToast('请先打开目标目录');
  const { hostId, path: remoteDir, names } = dir;
  for (const file of Array.from(fileList)) {
    if (!currentDirectory(dir)) return;
    if (file.size > 64 * 1024 * 1024) {
      showToast('单文件上传暂限制 64 MiB 以内');
      continue;
    }
    const overwrite = names.has(file.name);
    if (overwrite && !await showConfirm({
      title: '覆盖远程文件',
      message: `${$('sftp-host-select').selectedOptions[0].textContent}\n${remoteDir}/${file.name} 已存在，确认替换？`,
      confirmText: '覆盖',
    })) continue;
    if (!currentDirectory(dir)) return;
    showToast(`正在上传 ${file.name} (${formatBytes(file.size)}) …`, 'info');
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      if (!currentDirectory(dir)) return;
      await invoke('sftp_upload', { hostId, remoteDir, filename: file.name, dataB64: toBase64(buf), overwrite });
      names.add(file.name);
      showToast(`已上传：${file.name}`, 'info');
    } catch (err) {
      showToast(`上传 ${file.name} 失败: ${err}`);
    }
  }
  if (currentDirectory(dir)) sftpLoadDir(remoteDir);
}

$('sftp-path').addEventListener('input', invalidateSftp);
$('sftp-host-select').addEventListener('change', () => sftpLoadDir('/'));
$('sftp-refresh').addEventListener('click', () => sftpLoadDir($('sftp-path').value));
$('sftp-go').addEventListener('click', () => sftpLoadDir($('sftp-path').value));
$('sftp-path').addEventListener('keydown', e => { if (e.key === 'Enter') sftpLoadDir($('sftp-path').value); });
$('sftp-home').addEventListener('click', () => sftpLoadDir('~'));
$('sftp-up').addEventListener('click', () => {
  const cur = $('sftp-path').value.replace(/\/+$/, '');
  const idx = cur.lastIndexOf('/');
  sftpLoadDir(idx <= 0 ? '/' : cur.slice(0, idx));
});
let uploadDirectory = null;
$('sftp-upload')?.addEventListener('click', () => {
  uploadDirectory = sftpDirectory;
  if (!currentDirectory(uploadDirectory)) return showToast('请先打开目标目录');
  $('sftp-file-input')?.click();
});
$('sftp-file-input')?.addEventListener('change', async e => {
  await sftpUploadBrowserFiles(e.target.files, uploadDirectory);
  e.target.value = '';
});
(() => {
  const dz = $('sftp-drop-zone');
  if (!dz) return;
  dz.addEventListener('dragover', e => { e.preventDefault(); dz.classList.add('drag-over'); });
  dz.addEventListener('dragleave', () => dz.classList.remove('drag-over'));
  dz.addEventListener('drop', async e => {
    e.preventDefault();
    dz.classList.remove('drag-over');
    if (e.dataTransfer?.files?.length) await sftpUploadBrowserFiles(e.dataTransfer.files);
  });
})();
$('sftp-mkdir').addEventListener('click', () => {
  const dir = sftpDirectory;
  if (!currentDirectory(dir)) return showToast('请先打开目标目录');
  const { hostId } = dir;
  const cur = $('sftp-path').value.replace(/\/+$/, '');
  openSubModal('新建文件夹', '<label>文件夹名称<input id="sm-dir" type="text" placeholder="new-folder"></label>', '创建', async () => {
    if (!currentDirectory(dir)) return closeSubModal();
    const name = $('sm-dir').value;
    if (!name || name === '.' || name === '..' || /[\\/]/.test(name)) return showToast('文件夹名称无效');
    const full = (cur || '') + '/' + name;
    try {
      await invoke('sftp_mkdir', { hostId, path: full });
      closeSubModal();
      if (currentDirectory(dir)) sftpLoadDir(dir.path);
    } catch (err) { showToast(`创建失败: ${err}`); }
  });
});

/* ================= Keychain ================= */
async function refreshKeychain() {
  const grid = $('keychain-grid');
  grid.innerHTML = '';
  try {
    const items = await invoke('keychain_list');
    if (!items.length) {
      grid.innerHTML = '<div class="empty-state"><div class="big">🔑</div>暂无凭据，点击右上角「+ New credential」添加</div>';
      return;
    }
    items.forEach(it => {
      const card = document.createElement('div');
      card.className = 'item-card';
      card.innerHTML =
        `<div class="item-card-head"><span class="item-card-title">${escapeHtml(it.label)}</span><span class="pill info">${it.kind === 'key' ? '私钥' : '密码'}</span></div>` +
        `<div class="item-card-sub">用户: ${escapeHtml(it.username || '-')} · ${it.has_secret ? '已存凭据' : '无凭据'}</div>` +
        (it.key_path ? `<div class="item-card-code">${escapeHtml(it.key_path)}</div>` : '') +
        '<div class="item-card-foot"><button class="card-btn act-edit">编辑</button><button class="card-btn danger act-del">删除</button></div>';
      card.querySelector('.act-edit').addEventListener('click', () => openKeychainModal(it));
      card.querySelector('.act-del').addEventListener('click', async () => {
        if (!await showConfirm({ title: '删除凭据', message: `确定删除凭据「${it.label}」？`, confirmText: '删除' })) return;
        await invoke('keychain_delete', { id: it.id });
        refreshKeychain();
      });
      grid.appendChild(card);
    });
  } catch (err) {
    grid.innerHTML = `<div style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

function openKeychainModal(item) {
  const isEdit = !!item;
  openSubModal(
    isEdit ? '编辑凭据' : '新建凭据',
    `<label>名称<input id="kc-label" value="${escapeHtml(item?.label || '')}" placeholder="生产环境 root"></label>` +
    `<div class="form-grid"><label>类型<select id="kc-kind"><option value="password" ${item?.kind !== 'key' ? 'selected' : ''}>密码</option><option value="key" ${item?.kind === 'key' ? 'selected' : ''}>私钥</option></select></label>` +
    `<label>用户名<input id="kc-user" value="${escapeHtml(item?.username || 'root')}"></label></div>` +
    `<label>私钥路径（私钥类型）<input id="kc-keypath" value="${escapeHtml(item?.key_path || '')}" placeholder="${escapeHtml(defaultKeyPathPlaceholder())}"></label>` +
    `<label>密码 / 私钥口令${isEdit ? '（留空不修改）' : ''}<input id="kc-secret" type="password" placeholder="••••••"></label>`,
    '保存',
    async () => {
      const label = $('kc-label').value.trim();
      if (!label) { showToast('请填写名称'); return; }
      const secretVal = $('kc-secret').value;
      const input = {
        id: item?.id || null,
        label,
        kind: $('kc-kind').value,
        username: $('kc-user').value.trim(),
        key_path: $('kc-keypath').value.trim() || null,
        secret: secretVal ? secretVal : (isEdit ? null : ''),
      };
      try {
        await invoke('keychain_save', { input });
        closeSubModal();
        refreshKeychain();
      } catch (err) { showToast(`保存失败: ${err}`); }
    }
  );
}
$('btn-new-keychain').addEventListener('click', () => openKeychainModal(null));

/* ================= Port Forwarding ================= */
async function refreshPortForwards() {
  const tbody = $('pf-tbody');
  tbody.innerHTML = '';
  try {
    if (!allHosts.length) allHosts = await invoke('host_list');
    const [rules, running] = await Promise.all([invoke('pf_list'), invoke('pf_running')]);
    const runSet = new Set(running);
    const hostMap = new Map(allHosts.map(h => [h.id, h]));
    if (!rules.length) {
      tbody.innerHTML = '<tr><td colspan="5" style="text-align:center;color:#6b7690;padding:28px">暂无转发规则，点击「+ New rule」新增</td></tr>';
      return;
    }
    rules.forEach(r => {
      const h = hostMap.get(r.host_id);
      const isRun = runSet.has(r.id);
      const ftype = r.fwd_type || 'local';
      const typeLabel = ftype === 'remote' ? '远程 -R' : ftype === 'dynamic' ? 'SOCKS5 -D' : '本地 -L';
      const ruleText = ftype === 'dynamic'
        ? `SOCKS5 ${r.local_host}:${r.local_port}`
        : ftype === 'remote'
          ? `远程 ${r.remote_host}:${r.remote_port} → 本地 ${r.local_host}:${r.local_port}`
          : `本地 ${r.local_host}:${r.local_port} → 远程 ${r.remote_host}:${r.remote_port}`;
      const tr = document.createElement('tr');
      tr.innerHTML =
        `<td>${escapeHtml(r.label)} <span class="pill" style="margin-left:4px">${typeLabel}</span></td>` +
        `<td class="mono">${escapeHtml(h ? (h.label || h.hostname) : `#${r.host_id}`)}</td>` +
        `<td class="mono">${escapeHtml(ruleText)}</td>` +
        `<td><span class="pill ${isRun ? 'ok' : ''}">${isRun ? '运行中' : '已停止'}</span></td>` +
        `<td style="display:flex;gap:5px">` +
        `<button class="card-btn act-toggle">${isRun ? '停止' : '启动'}</button>` +
        `<button class="card-btn act-edit">编辑</button>` +
        `<button class="card-btn danger act-del">删除</button>` +
        `</td>`;
      tr.querySelector('.act-toggle').addEventListener('click', async () => {
        try {
          if (isRun) await invoke('pf_stop', { id: r.id });
          else await invoke('pf_start', { id: r.id });
          showToast(isRun ? '已停止转发' : '端口转发已启动', 'info');
          refreshPortForwards();
        } catch (err) { showToast(String(err)); }
      });
      tr.querySelector('.act-edit').addEventListener('click', () => openPfModal(r));
      tr.querySelector('.act-del').addEventListener('click', async () => {
        if (!await showConfirm({ title: '删除转发规则', message: `确定删除规则「${r.label}」？`, confirmText: '删除' })) return;
        await invoke('pf_delete', { id: r.id });
        refreshPortForwards();
      });
      tbody.appendChild(tr);
    });
  } catch (err) {
    tbody.innerHTML = `<tr><td colspan="5" style="color:#f87171">${escapeHtml(err)}</td></tr>`;
  }
}

async function openPfModal(rule) {
  if (!allHosts.length) allHosts = await invoke('host_list');
  if (!allHosts.length) { showToast('请先在 Hosts 中添加主机'); return; }
  const opts = allHosts.map(h => `<option value="${h.id}" ${rule?.host_id === h.id ? 'selected' : ''}>${escapeHtml(h.label || h.hostname)} (${escapeHtml(h.username)}@${escapeHtml(h.hostname)})</option>`).join('');
  const curType = rule?.fwd_type || 'local';
  openSubModal(
    rule ? '编辑端口转发' : '新建端口转发',
    `<label>名称<input id="pf-label" value="${escapeHtml(rule?.label || '')}" placeholder="MySQL 隧道 / SOCKS5 代理"></label>` +
    `<label>转发类型<select id="pf-type">` +
    `<option value="local" ${curType === 'local' ? 'selected' : ''}>本地转发 (-L)：本地端口 → 远程目标</option>` +
    `<option value="remote" ${curType === 'remote' ? 'selected' : ''}>远程转发 (-R)：远程监听端口 → 本地目标</option>` +
    `<option value="dynamic" ${curType === 'dynamic' ? 'selected' : ''}>动态转发 (-D)：本地 SOCKS5 代理</option>` +
    `</select></label>` +
    `<label>通过 SSH 主机<select id="pf-host">${opts}</select></label>` +
    `<div class="form-grid"><label id="pf-lh-lbl">本地地址<input id="pf-lh" value="${escapeHtml(rule?.local_host || '127.0.0.1')}"></label>` +
    `<label id="pf-lp-lbl">本地端口<input id="pf-lp" type="number" value="${rule?.local_port || (curType === 'dynamic' ? 1080 : 3307)}"></label></div>` +
    `<div class="form-grid" id="pf-remote-row"><label id="pf-rh-lbl">目标地址<input id="pf-rh" value="${escapeHtml(rule?.remote_host || '127.0.0.1')}"></label>` +
    `<label id="pf-rp-lbl">目标端口<input id="pf-rp" type="number" value="${rule?.remote_port || 3306}"></label></div>` +
    `<div id="pf-type-hint" style="font-size:11.5px;color:var(--text-muted);margin-top:4px"></div>`,
    '保存',
    async () => {
      const label = $('pf-label').value.trim() || '未命名隧道';
      const fwd_type = $('pf-type').value || 'local';
      const input = {
        id: rule?.id || null,
        label,
        host_id: parseInt($('pf-host').value, 10),
        fwd_type,
        local_host: $('pf-lh').value.trim() || '127.0.0.1',
        local_port: parseInt($('pf-lp').value, 10) || 0,
        remote_host: fwd_type === 'dynamic' ? '0.0.0.0' : ($('pf-rh').value.trim() || '127.0.0.1'),
        remote_port: fwd_type === 'dynamic' ? 0 : (parseInt($('pf-rp').value, 10) || 0),
      };
      if (!input.local_port || (fwd_type !== 'dynamic' && !input.remote_port)) {
        showToast('请填写有效端口');
        return;
      }
      try {
        await invoke('pf_save', { input });
        closeSubModal();
        refreshPortForwards();
      } catch (err) { showToast(`保存失败: ${err}`); }
    }
  );
  setTimeout(() => {
    const syncPfTypeUI = () => {
      const t = $('pf-type')?.value || 'local';
      const remoteRow = $('pf-remote-row');
      if (remoteRow) remoteRow.hidden = t === 'dynamic';
      const hint = $('pf-type-hint');
      if (hint) {
        hint.textContent = t === 'dynamic'
          ? '启动后将在本地开启无认证 SOCKS5 代理，可配置浏览器或工具走 ssh 隧道访问内网。'
          : t === 'remote'
            ? '启动后会在远程 SSH 主机监听目标端口并转发到本地服务（公网绑定需远程 sshd 开启 GatewayPorts）。'
            : '启动后将在本地监听端口，通过 SSH 主机转发到目标地址与端口。';
      }
      if (!rule && t === 'dynamic' && $('pf-lp')?.value === '3307') $('pf-lp').value = '1080';
      if (!rule && t === 'local' && $('pf-lp')?.value === '1080') $('pf-lp').value = '3307';
    };
    $('pf-type')?.addEventListener('change', syncPfTypeUI);
    syncPfTypeUI();
  }, 20);
}
$('btn-new-pf').addEventListener('click', () => openPfModal(null));

/* ================= Snippets ================= */
async function refreshSnippets() {
  const grid = $('snippets-grid');
  grid.innerHTML = '';
  try {
    const items = await invoke('snippet_list');
    if (!items.length) {
      grid.innerHTML = '<div class="empty-state"><div class="big">&lt;/&gt;</div>暂无 Snippet，点击「+ New snippet」保存常用命令</div>';
      return;
    }
    items.forEach(s => {
      const card = document.createElement('div');
      card.className = 'item-card';
      card.innerHTML =
        `<div class="item-card-head"><span class="item-card-title">${escapeHtml(s.label)}</span><span class="pill">${escapeHtml(s.group_name)}</span></div>` +
        `<div class="item-card-code">${escapeHtml(s.command)}</div>` +
        '<div class="item-card-foot">' +
        '<button class="card-btn act-run">运行</button>' +
        '<button class="card-btn act-copy">复制</button>' +
        '<button class="card-btn act-edit">编辑</button>' +
        '<button class="card-btn danger act-del">删除</button>' +
        '</div>';
      card.querySelector('.act-run').addEventListener('click', () => runSnippetWithVars(s.command, { exec: true, title: s.label }));
      card.querySelector('.act-copy').addEventListener('click', () => {
        navigator.clipboard?.writeText(s.command);
        showToast('已复制命令', 'info');
      });
      card.querySelector('.act-edit').addEventListener('click', () => openSnippetModal(s));
      card.querySelector('.act-del').addEventListener('click', async () => {
        if (!await showConfirm({ title: '删除 Snippet', message: `确定删除 Snippet「${s.label}」？`, confirmText: '删除' })) return;
        await invoke('snippet_delete', { id: s.id });
        refreshSnippets();
      });
      grid.appendChild(card);
    });
  } catch (err) {
    grid.innerHTML = `<div style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

function openSnippetModal(item) {
  openSubModal(
    item ? '编辑 Snippet' : '新建 Snippet',
    `<div class="form-grid"><label>名称<input id="sn-label" value="${escapeHtml(item?.label || '')}" placeholder="查看磁盘空间"></label>` +
    `<label>分组<input id="sn-group" value="${escapeHtml(item?.group_name || '默认')}"></label></div>` +
    `<label>命令内容<textarea id="sn-cmd" placeholder="df -h">${escapeHtml(item?.command || '')}</textarea></label>`,
    '保存',
    async () => {
      const label = $('sn-label').value.trim();
      const command = $('sn-cmd').value.trim();
      if (!label || !command) { showToast('请填写名称和命令'); return; }
      try {
        await invoke('snippet_save', { input: { id: item?.id || null, label, group_name: $('sn-group').value.trim() || '默认', command } });
        closeSubModal();
        refreshSnippets();
      } catch (err) { showToast(`保存失败: ${err}`); }
    }
  );
}
$('btn-new-snippet').addEventListener('click', () => openSnippetModal(null));

/* ================= Known Hosts ================= */
let knownCache = [];
async function refreshKnownHosts() {
  try {
    knownCache = await invoke('known_hosts_list_v2');
  } catch (err) {
    $('known-tbody').innerHTML = `<tr><td colspan="4" style="color:#f87171">${escapeHtml(err)}</td></tr>`;
    return;
  }
  renderKnownHosts();
}
function renderKnownHosts() {
  const q = $('known-search').value.trim().toLowerCase();
  const tbody = $('known-tbody');
  tbody.innerHTML = '';
  const list = knownCache.filter(k => !q || k.target.toLowerCase().includes(q) || k.fingerprint.toLowerCase().includes(q));
  if (!list.length) {
    tbody.innerHTML = '<tr><td colspan="4" style="text-align:center;color:#6b7690;padding:28px">暂无已记录的主机指纹</td></tr>';
    return;
  }
  list.forEach(k => {
    const tr = document.createElement('tr');
    tr.innerHTML =
      `<td class="mono">${escapeHtml(k.target)}</td>` +
      `<td class="mono">${escapeHtml(k.fingerprint)}</td>` +
      `<td class="mono">${formatTime(k.first_seen)}</td>` +
      `<td><button class="card-btn danger act-del">删除</button></td>`;
    tr.querySelector('.act-del').addEventListener('click', async () => {
      if (!await showConfirm({ title: '移除信任指纹', message: `确定移除 ${k.target} 的信任指纹？`, confirmText: '移除' })) return;
      await invoke('known_host_delete', { target: k.target });
      refreshKnownHosts();
    });
    tbody.appendChild(tr);
  });
}
$('known-search').addEventListener('input', renderKnownHosts);

/* ================= Logs ================= */
async function refreshLogs() {
  const tbody = $('logs-tbody');
  tbody.innerHTML = '';
  try {
    const items = await invoke('logs_list', { limit: 200 });
    if (!items.length) {
      tbody.innerHTML = '<tr><td colspan="4" style="text-align:center;color:#6b7690;padding:28px">暂无连接日志</td></tr>';
      return;
    }
    items.forEach(l => {
      const tr = document.createElement('tr');
      tr.innerHTML =
        `<td class="mono">${formatTime(l.ts)}</td>` +
        `<td><span class="pill ${escapeHtml(l.level)}">${escapeHtml(l.level.toUpperCase())}</span></td>` +
        `<td class="mono">${escapeHtml(l.target)}</td>` +
        `<td>${escapeHtml(l.message)}</td>`;
      tbody.appendChild(tr);
    });
  } catch (err) {
    tbody.innerHTML = `<tr><td colspan="4" style="color:#f87171">${escapeHtml(err)}</td></tr>`;
  }
}
$('btn-logs-refresh').addEventListener('click', refreshLogs);
$('btn-logs-clear').addEventListener('click', async () => {
  if (!await showConfirm({ title: '清空日志', message: '确定清空所有连接与传输日志？', confirmText: '清空' })) return;
  await invoke('logs_clear');
  refreshLogs();
});

/* ================= 终端聚焦与 Resize ================= */
$('term-stack').addEventListener('mousedown', e => {
  if (e.target.closest('.term-holder')) e.preventDefault();
});
/* ================= 丝滑指针拖拽分屏（替代卡顿的 HTML5 Drag） ================= */
function getDropZone(rect, clientX, clientY) {
  const rx = (clientX - rect.left) / Math.max(1, rect.width);
  const ry = (clientY - rect.top) / Math.max(1, rect.height);
  if (ry < 0.25) return 'top';
  if (ry > 0.75) return 'bottom';
  if (rx < 0.30) return 'left';
  if (rx > 0.70) return 'right';
  const dTop = ry;
  const dBottom = 1 - ry;
  const dLeft = rx;
  const dRight = 1 - rx;
  const m = Math.min(dTop, dBottom, dLeft, dRight);
  if (m === dTop) return 'top';
  if (m === dBottom) return 'bottom';
  return m === dLeft ? 'left' : 'right';
}

function ensureDropOverlay() {
  let ov = $('split-drop-overlay');
  if (!ov) {
    ov = document.createElement('div');
    ov.id = 'split-drop-overlay';
    ov.hidden = true;
    ov.innerHTML = '<div id="split-drop-hint"></div>';
  }
  const host = $('term-stack') || $('term-view');
  if (host && ov.parentNode !== host) host.appendChild(ov);
  return ov;
}

function ensureDragGhost() {
  let g = $('drag-ghost');
  if (!g) {
    g = document.createElement('div');
    g.id = 'drag-ghost';
    g.hidden = true;
    g.innerHTML = '<span class="dot"></span><span id="drag-ghost-name"></span>';
    document.body.appendChild(g);
  }
  return g;
}

function showDropHint(zone, selfOnly = false) {
  const ov = ensureDropOverlay();
  const hint = $('split-drop-hint');
  if (selfOnly) {
    hint.classList.add('self-only');
    hint.style.left = '0';
    hint.style.top = '0';
    hint.style.width = '100%';
    hint.style.height = '100%';
    hint.textContent = '当前已显示此会话，请拖动其他标签到此区域分屏';
    ov.hidden = false;
    return;
  }
  hint.classList.remove('self-only');
  const styles = {
    left: { left: '0', top: '0', width: '50%', height: '100%', text: '← 左右分屏（放到左侧）' },
    right: { left: '50%', top: '0', width: '50%', height: '100%', text: '→ 左右分屏（放到右侧）' },
    top: { left: '0', top: '0', width: '100%', height: '50%', text: '↑ 上下分屏（放到上方）' },
    bottom: { left: '0', top: '50%', width: '100%', height: '50%', text: '↓ 上下分屏（放到下方）' },
  };
  const st = styles[zone] || styles.right;
  hint.style.left = st.left;
  hint.style.top = st.top;
  hint.style.width = st.width;
  hint.style.height = st.height;
  hint.textContent = st.text;
  ov.hidden = false;
}

function reorderSessionTab(sid, targetSid, insertAfter = false) {
  if (!sid || !targetSid || sid === targetSid) return false;
  if (!sessions.has(sid) || !sessions.has(targetSid)) return false;
  const entries = [...sessions.entries()];
  const fromIdx = entries.findIndex(([k]) => k === sid);
  if (fromIdx === -1) return false;
  const [moved] = entries.splice(fromIdx, 1);
  let toIdx = entries.findIndex(([k]) => k === targetSid);
  if (toIdx === -1) return false;
  if (insertAfter) toIdx += 1;
  entries.splice(toIdx, 0, moved);
  sessions.clear();
  entries.forEach(([k, v]) => sessions.set(k, v));

  const tabsBar = $('session-tabs');
  if (tabsBar && typeof tabsBar.insertBefore === 'function') {
    entries.forEach(([, v]) => {
      if (v.tabEl) tabsBar.appendChild?.(v.tabEl);
    });
  }
  return true;
}

function clearTabReorderIndicators() {
  document.querySelectorAll?.('.session-tab.drop-before, .session-tab.drop-after')?.forEach(el => {
    el.classList.remove('drop-before', 'drop-after');
  });
}

function attachPointerSplitDrag(el, sid, label, allowStart) {
  el.addEventListener('pointerdown', e => {
    if (e.button !== 0) return;
    if (allowStart && !allowStart(e)) return;
    e.preventDefault();
    const pointerId = e.pointerId;
    const startX = e.clientX;
    const startY = e.clientY;
    let started = false;
    let done = false;
    let currentZone = null;
    let detachMode = false;
    let reorderTarget = null; // { sid, after }
    let captured = false;

    const isSelfOnly = () => paneIds.length === 1 && paneIds[0] === sid;
    const canDetach = () => paneIds.length > 1 && paneIds.includes(sid);

    const onMove = mv => {
      if (done) return;
      if (mv.pointerId != null && pointerId != null && mv.pointerId !== pointerId) return;
      const dx = mv.clientX - startX;
      const dy = mv.clientY - startY;
      if (!started) {
        if (Math.hypot(dx, dy) < 6) return;
        started = true;
        draggingTabId = sid;
        try {
          if (pointerId != null && el.setPointerCapture) {
            el.setPointerCapture(pointerId);
            captured = true;
          }
        } catch (err) {}
        const ghost = ensureDragGhost();
        const nameEl = $('drag-ghost-name');
        if (nameEl) nameEl.textContent = sessions.get(sid)?.name || label;
        ghost.hidden = false;
        // 向下拖出顶栏时自动切到终端视图，方便直接分屏
        if (mv.clientY > 42 && !$('term-view').classList.contains('active')) {
          switchView('term');
        }
      }
      const ghost = ensureDragGhost();
      const nameEl = $('drag-ghost-name');
      ghost.style.transform = `translate3d(${mv.clientX + 12}px, ${mv.clientY + 12}px, 0)`;

      const topbarRect = $('topbar')?.getBoundingClientRect();
      const overTopbar = canDetach() && topbarRect && mv.clientY <= topbarRect.bottom + 10;
      const overTabsReorder = !canDetach() && topbarRect && mv.clientY <= topbarRect.bottom + 8 && el.classList?.contains('session-tab');
      const tabsBar = $('session-tabs');
      clearTabReorderIndicators();
      reorderTarget = null;
      if (overTopbar) {
        detachMode = true;
        currentZone = null;
        tabsBar?.classList.add('drop-detach');
        ghost.classList.add('detach-mode');
        if (nameEl) nameEl.textContent = '↑ 移出分屏（恢复独立标签）';
        const ov = $('split-drop-overlay');
        if (ov) ov.hidden = true;
        return;
      }
      if (overTabsReorder) {
        detachMode = false;
        currentZone = null;
        tabsBar?.classList.remove('drop-detach');
        ghost.classList.remove('detach-mode');
        if (nameEl) nameEl.textContent = sessions.get(sid)?.name || label;
        const ov = $('split-drop-overlay');
        if (ov) ov.hidden = true;
        // 找到鼠标横向悬停的目标独立标签
        for (const [otherId, otherSess] of sessions.entries()) {
          if (otherId === sid || otherSess.tabEl.classList?.contains('in-workspace')) continue;
          const r = otherSess.tabEl.getBoundingClientRect?.();
          if (!r || r.width <= 0) continue;
          if (mv.clientX >= r.left && mv.clientX <= r.right) {
            const after = mv.clientX >= r.left + r.width / 2;
            otherSess.tabEl.classList.add(after ? 'drop-after' : 'drop-before');
            reorderTarget = { sid: otherId, after };
            break;
          }
        }
        return;
      }

      detachMode = false;
      tabsBar?.classList.remove('drop-detach');
      ghost.classList.remove('detach-mode');
      if (nameEl) nameEl.textContent = sessions.get(sid)?.name || label;

      const stackRect = $('term-stack').getBoundingClientRect();
      const inside =
        mv.clientX >= stackRect.left &&
        mv.clientX <= stackRect.right &&
        mv.clientY >= stackRect.top &&
        mv.clientY <= stackRect.bottom;
      if (inside) {
        if (isSelfOnly()) {
          currentZone = null;
          showDropHint(null, true);
        } else {
          currentZone = getDropZone(stackRect, mv.clientX, mv.clientY);
          showDropHint(currentZone, false);
        }
      } else {
        currentZone = null;
        const ov = $('split-drop-overlay');
        if (ov) ov.hidden = true;
      }
    };

    const finish = (commit, ev) => {
      if (done) return;
      if (ev && ev.pointerId != null && pointerId != null && ev.pointerId !== pointerId) return;
      done = true;
      document.removeEventListener('pointermove', onMove, true);
      document.removeEventListener('pointerup', onUp, true);
      document.removeEventListener('pointercancel', onCancel, true);
      el.removeEventListener('lostpointercapture', onLostCapture);
      window.removeEventListener('blur', onBlur);
      if (captured) {
        try {
          if (pointerId != null && el.hasPointerCapture?.(pointerId)) el.releasePointerCapture(pointerId);
        } catch (err) {}
      }
      const ov = $('split-drop-overlay');
      if (ov) ov.hidden = true;
      const ghost = $('drag-ghost');
      if (ghost) {
        ghost.hidden = true;
        ghost.classList.remove('detach-mode');
      }
      $('session-tabs')?.classList.remove('drop-detach');
      clearTabReorderIndicators();
      if (commit && started) {
        if (detachMode && canDetach()) {
          detachFromSplit(sid);
        } else if (reorderTarget) {
          reorderSessionTab(sid, reorderTarget.sid, reorderTarget.after);
        } else if (currentZone && !isSelfOnly()) {
          addSessionToSplit(sid, currentZone);
        }
      }
      // 阻止拖拽结束后误触发 click
      if (started) {
        const suppress = cev => { cev.stopPropagation(); cev.preventDefault(); };
        el.addEventListener('click', suppress, { capture: true, once: true });
        setTimeout(() => el.removeEventListener('click', suppress, { capture: true }), 0);
      }
      draggingTabId = null;
    };

    const onUp = ev => finish(true, ev);
    const onCancel = ev => finish(false, ev);
    const onLostCapture = ev => finish(false, ev);
    const onBlur = () => finish(false);

    document.addEventListener('pointermove', onMove, true);
    document.addEventListener('pointerup', onUp, true);
    document.addEventListener('pointercancel', onCancel, true);
    el.addEventListener('lostpointercapture', onLostCapture);
    window.addEventListener('blur', onBlur);
  });
}

window.addEventListener('resize', () => {
  paneIds.forEach(pid => { sessions.get(pid)?.fit.fit(); });
});

/* ================= ZMODEM (lrzsz) 事件 ================= */
listen('zmodem-request-upload', ev => {
  const sid = ev.payload?.sid;
  if (!sid) return;
  const input = document.createElement('input');
  input.type = 'file';
  input.style.display = 'none';
  document.body.appendChild(input);
  let handled = false;
  const cleanup = () => { input.remove(); };
  input.addEventListener('change', async () => {
    handled = true;
    const file = input.files?.[0];
    cleanup();
    if (!file) {
      await invoke('zmodem_cancel_upload', { id: sid });
      return;
    }
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      showToast(`正在上传 ${file.name} (${buf.length} bytes)…`, 'info');
      await invoke('zmodem_provide_upload', { id: sid, filename: file.name, data: toBase64(buf) });
    } catch (err) {
      showToast(`rz 上传失败: ${err}`);
      await invoke('zmodem_cancel_upload', { id: sid });
    }
  });
  input.addEventListener('cancel', async () => {
    if (handled) return;
    handled = true;
    cleanup();
    await invoke('zmodem_cancel_upload', { id: sid });
  });
  input.click();
});

function fmtBytes(n) {
  if (!n || n <= 0) return '0 B';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(2)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

let zmHideTimer = null;
$('zm-close').addEventListener('click', () => { $('zmodem-card').hidden = true; });

listen('zmodem-progress', ev => {
  const { mode, name, done = 0, total = 0, pct = 0, speed = 0, finished = false } = ev.payload || {};
  const card = $('zmodem-card');
  const badge = $('zm-badge');
  const bar = $('zm-bar');
  card.hidden = false;
  clearTimeout(zmHideTimer);

  const isUp = mode === 'upload';
  badge.textContent = isUp ? '↑ 上传' : '↓ 下载';
  badge.className = 'pill ' + (finished ? 'ok' : (isUp ? 'warn' : 'info'));
  $('zm-name').textContent = name || '传输中…';
  bar.style.width = `${Math.max(0, Math.min(100, pct))}%`;
  bar.classList.toggle('done', !!finished);
  $('zm-size').textContent = total > 0 ? `${fmtBytes(done)} / ${fmtBytes(total)}` : fmtBytes(done);
  $('zm-speed').textContent = `${fmtBytes(speed)}/s`;
  $('zm-pct').textContent = total > 0 ? `${pct}%` : (finished ? '100%' : '…');
  setStatus(`${isUp ? '上传' : '下载'} ${name}: ${total > 0 ? pct + '%' : fmtBytes(done)} (${fmtBytes(speed)}/s)`);

  if (finished) {
    zmHideTimer = setTimeout(() => { card.hidden = true; }, 3000);
  }
});

listen('zmodem-saved', async ev => {
  const { sid, name, path, size } = ev.payload || {};
  const s = sid ? sessions.get(sid) : null;
  if (s) s.term.writeln(`\r\n\x1b[32m[lrzsz] 已下载: ${path} (${size} bytes)\x1b[0m\r\n`);
  setStatus(`已下载 ${name}`);
  showToast(`已下载到 ${path}`, 'info');
  if (path && await showConfirm({
    title: '下载完成',
    message: `文件「${name}」(${fmtBytes(size)}) 已保存到：\n${path}\n\n是否立即打开所在文件夹？`,
    confirmText: '打开目录',
    cancelText: '关闭',
    danger: false,
  })) {
    invoke('open_in_explorer', { path });
  }
});

listen('zmodem-uploaded', ev => {
  const { sid, name, size } = ev.payload || {};
  const s = sid ? sessions.get(sid) : null;
  if (s) s.term.writeln(`\r\n\x1b[32m[lrzsz] 已上传: ${name} (${size} bytes)\x1b[0m\r\n`);
  setStatus(`已上传 ${name}`);
  showToast(`已上传「${name}」(${size} bytes)`, 'info');
});

listen('zmodem-status', ev => {
  const msg = ev.payload?.msg;
  if (msg) setStatus(msg);
});

listen('zmodem-error', ev => {
  const { sid, error } = ev.payload || {};
  $('zmodem-card').hidden = true;
  clearTimeout(zmHideTimer);
  const s = sid ? sessions.get(sid) : null;
  if (s) s.term.writeln(`\r\n\x1b[31m[lrzsz] 错误: ${error}\x1b[0m\r\n`);
  setStatus(`lrzsz 错误: ${error}`);
  showToast(`lrzsz 错误: ${error}`);
});

/* ================= 主题 / 外观 / 快捷键设置 ================= */
const THEMES = {
  'termix-light': {
    name: 'Termix Light',
    badge: 'light',
    vars: {
      '--bg-main': '#f4f6fa', '--bg-chrome': '#eaeef5', '--bg-card': '#ffffff',
      '--bg-card-hover': '#f0f4fc', '--bg-input': '#f8fafc', '--bg-term': '#e6ecef',
      '--border': '#d7dee8', '--border-card': '#d2dae6', '--border-strong': '#bcc7d6',
      '--text': '#1f2937', '--text-strong': '#0f172a', '--text-muted': '#64748b',
      '--accent': '#10b981', '--accent-hover': '#059669',
    },
    term: {
      background: '#e6ecef', foreground: '#1f2937', cursor: '#10b981', selectionBackground: '#b7dfd0',
      black: '#1f2937', red: '#dc2626', green: '#059669', yellow: '#b45309',
      blue: '#2563eb', magenta: '#7c3aed', cyan: '#0891b2', white: '#64748b',
      brightBlack: '#475569', brightRed: '#ef4444', brightGreen: '#10b981', brightYellow: '#d97706',
      brightBlue: '#3b82f6', brightMagenta: '#8b5cf6', brightCyan: '#06b6d4', brightWhite: '#0f172a',
    },
  },
  'flexoki-dark': {
    name: 'Flexoki Dark',
    badge: 'new',
    vars: {
      '--bg-main': '#100f0f', '--bg-chrome': '#161515', '--bg-card': '#1c1b1a',
      '--bg-card-hover': '#282726', '--bg-input': '#100f0f', '--bg-term': '#100f0f',
      '--border': '#282726', '--border-card': '#343331', '--border-strong': '#403e3c',
      '--text': '#cecdc3', '--text-strong': '#fffcf0', '--text-muted': '#878580',
      '--accent': '#879a39', '--accent-hover': '#66800b',
    },
    term: {
      background: '#100f0f', foreground: '#cecdc3', cursor: '#cecdc3', selectionBackground: '#403e3c',
      black: '#100f0f', red: '#d14d41', green: '#879a39', yellow: '#d0a215',
      blue: '#4385be', magenta: '#8b7ec8', cyan: '#3aa99f', white: '#cecdc3',
      brightBlack: '#575653', brightRed: '#af3029', brightGreen: '#66800b', brightYellow: '#ad8301',
      brightBlue: '#205ea6', brightMagenta: '#5e409d', brightCyan: '#24837b', brightWhite: '#fffcf0',
    },
  },
  'flexoki-light': {
    name: 'Flexoki Light',
    badge: 'new',
    vars: {
      '--bg-main': '#fffcf0', '--bg-chrome': '#f2f0e5', '--bg-card': '#fcfaf0',
      '--bg-card-hover': '#e6e4d9', '--bg-input': '#f2f0e5', '--bg-term': '#fffcf0',
      '--border': '#e6e4d9', '--border-card': '#dad8ce', '--border-strong': '#cecdc3',
      '--text': '#100f0f', '--text-strong': '#100f0f', '--text-muted': '#6f6e69',
      '--accent': '#66800b', '--accent-hover': '#4e6308',
    },
    term: {
      background: '#fffcf0', foreground: '#100f0f', cursor: '#100f0f', selectionBackground: '#dad8ce',
      black: '#100f0f', red: '#af3029', green: '#66800b', yellow: '#ad8301',
      blue: '#205ea6', magenta: '#5e409d', cyan: '#24837b', white: '#6f6e69',
      brightBlack: '#575653', brightRed: '#d14d41', brightGreen: '#879a39', brightYellow: '#d0a215',
      brightBlue: '#4385be', brightMagenta: '#8b7ec8', brightCyan: '#3aa99f', brightWhite: '#fffcf0',
    },
  },
  'kanagawa-wave': {
    name: 'Kanagawa Wave',
    vars: {
      '--bg-main': '#1f1f28', '--bg-chrome': '#16161d', '--bg-card': '#2a2a37',
      '--bg-card-hover': '#363646', '--bg-input': '#16161d', '--bg-term': '#1f1f28',
      '--border': '#2a2a37', '--border-card': '#363646', '--border-strong': '#54546d',
      '--text': '#dcd7ba', '--text-strong': '#f2e8cf', '--text-muted': '#938aa9',
      '--accent': '#7e9cd8', '--accent-hover': '#658594',
    },
    term: {
      background: '#1f1f28', foreground: '#dcd7ba', cursor: '#c8c093', selectionBackground: '#2d4f67',
      black: '#090618', red: '#c34043', green: '#76946a', yellow: '#c0a36e',
      blue: '#7e9cd8', magenta: '#957fb8', cyan: '#6a9589', white: '#c8c093',
      brightBlack: '#727169', brightRed: '#e82424', brightGreen: '#98bb6c', brightYellow: '#e6c384',
      brightBlue: '#7fb4ca', brightMagenta: '#938aa9', brightCyan: '#7aa89f', brightWhite: '#dcd7ba',
    },
  },
  'kanagawa-dragon': {
    name: 'Kanagawa Dragon',
    vars: {
      '--bg-main': '#181616', '--bg-chrome': '#0d0c0c', '--bg-card': '#222020',
      '--bg-card-hover': '#2d2b2a', '--bg-input': '#121010', '--bg-term': '#181616',
      '--border': '#282727', '--border-card': '#393836', '--border-strong': '#4d4a46',
      '--text': '#c5c9c5', '--text-strong': '#e6e8e6', '--text-muted': '#8a8980',
      '--accent': '#8ba4b0', '--accent-hover': '#6a9589',
    },
    term: {
      background: '#181616', foreground: '#c5c9c5', cursor: '#c8c093', selectionBackground: '#2d4f67',
      black: '#0d0c0c', red: '#c4746e', green: '#8a9a7b', yellow: '#c4b28a',
      blue: '#8ba4b0', magenta: '#a292a3', cyan: '#8ea4a2', white: '#c8c093',
      brightBlack: '#a6a69c', brightRed: '#e46876', brightGreen: '#87a987', brightYellow: '#e6c384',
      brightBlue: '#7fb4ca', brightMagenta: '#938aa9', brightCyan: '#7aa89f', brightWhite: '#c5c9c5',
    },
  },
  'kanagawa-lotus': {
    name: 'Kanagawa Lotus',
    badge: 'light',
    vars: {
      '--bg-main': '#f2ecbc', '--bg-chrome': '#e5ddb0', '--bg-card': '#f7f3d0',
      '--bg-card-hover': '#ebe4b7', '--bg-input': '#e7dba0', '--bg-term': '#f2ecbc',
      '--border': '#d5cea3', '--border-card': '#c9c295', '--border-strong': '#b5aea7',
      '--text': '#545464', '--text-strong': '#2a2a37', '--text-muted': '#716e61',
      '--accent': '#4d699b', '--accent-hover': '#3d5580',
    },
    term: {
      background: '#f2ecbc', foreground: '#545464', cursor: '#43436c', selectionBackground: '#c9cbd1',
      black: '#1f1f28', red: '#c84053', green: '#6f894e', yellow: '#77713f',
      blue: '#4d699b', magenta: '#b35b79', cyan: '#597b75', white: '#545464',
      brightBlack: '#8a8980', brightRed: '#d7474b', brightGreen: '#6e915f', brightYellow: '#836f4a',
      brightBlue: '#6693bf', brightMagenta: '#624c83', brightCyan: '#5e857a', brightWhite: '#43436c',
    },
  },
  'hacker-blue': {
    name: 'Hacker Blue',
    vars: {
      '--bg-main': '#050b14', '--bg-chrome': '#030810', '--bg-card': '#0b1422',
      '--bg-card-hover': '#111e33', '--bg-input': '#040912', '--bg-term': '#040911',
      '--border': '#0e1d33', '--border-card': '#142a4a', '--border-strong': '#1f4170',
      '--text': '#7cc4ff', '--text-strong': '#bae0ff', '--text-muted': '#4a85b8',
      '--accent': '#38bdf8', '--accent-hover': '#0ea5e9',
    },
    term: {
      background: '#040911', foreground: '#38bdf8', cursor: '#38bdf8', selectionBackground: '#0c4a6e',
      black: '#0f172a', red: '#f87171', green: '#34d399', yellow: '#fbbf24',
      blue: '#38bdf8', magenta: '#a78bfa', cyan: '#22d3ee', white: '#bae6fd',
      brightBlack: '#334155', brightRed: '#fca5a5', brightGreen: '#6ee7b7', brightYellow: '#fde047',
      brightBlue: '#7dd3fc', brightMagenta: '#c4b5fd', brightCyan: '#67e8f9', brightWhite: '#e0f2fe',
    },
  },
  'hacker-green': {
    name: 'Hacker Green',
    vars: {
      '--bg-main': '#050e06', '--bg-chrome': '#040a04', '--bg-card': '#0b190d',
      '--bg-card-hover': '#112514', '--bg-input': '#040905', '--bg-term': '#030a04',
      '--border': '#102412', '--border-card': '#18361c', '--border-strong': '#235229',
      '--text': '#5ef268', '--text-strong': '#9efca4', '--text-muted': '#3a9942',
      '--accent': '#22c55e', '--accent-hover': '#16a34a',
    },
    term: {
      background: '#030a04', foreground: '#39ff14', cursor: '#39ff14', selectionBackground: '#14532d',
      black: '#052e16', red: '#f87171', green: '#39ff14', yellow: '#facc15',
      blue: '#38bdf8', magenta: '#c084fc', cyan: '#2dd4bf', white: '#86efac',
      brightBlack: '#166534', brightRed: '#fca5a5', brightGreen: '#86efac', brightYellow: '#fef08a',
      brightBlue: '#7dd3fc', brightMagenta: '#d8b4fe', brightCyan: '#5eead4', brightWhite: '#dcfce7',
    },
  },
  'hacker-red': {
    name: 'Hacker Red',
    vars: {
      '--bg-main': '#120505', '--bg-chrome': '#0c0303', '--bg-card': '#1e0909',
      '--bg-card-hover': '#2c0d0d', '--bg-input': '#0e0404', '--bg-term': '#140404',
      '--border': '#2e0f0f', '--border-card': '#421616', '--border-strong': '#5e1f1f',
      '--text': '#f87171', '--text-strong': '#fecaca', '--text-muted': '#b34b4b',
      '--accent': '#ef4444', '--accent-hover': '#dc2626',
    },
    term: {
      background: '#140404', foreground: '#ff4d4f', cursor: '#ff4d4f', selectionBackground: '#7f1d1d',
      black: '#2a0a0a', red: '#ff4d4f', green: '#4ade80', yellow: '#fbbf24',
      blue: '#60a5fa', magenta: '#f472b6', cyan: '#22d3ee', white: '#fca5a5',
      brightBlack: '#7f1d1d', brightRed: '#ff7875', brightGreen: '#86efac', brightYellow: '#fde047',
      brightBlue: '#93c5fd', brightMagenta: '#f9a8d4', brightCyan: '#67e8f9', brightWhite: '#fee2e2',
    },
  },
  'everforest-dark': {
    name: 'Everforest Dark',
    vars: {
      '--bg-main': '#2d353b', '--bg-chrome': '#232a2e', '--bg-card': '#343f44',
      '--bg-card-hover': '#3d484d', '--bg-input': '#272e33', '--bg-term': '#2d353b',
      '--border': '#3d484d', '--border-card': '#475258', '--border-strong': '#56635f',
      '--text': '#d3c6aa', '--text-strong': '#eae2cf', '--text-muted': '#859289',
      '--accent': '#a7c080', '--accent-hover': '#8ea868',
    },
    term: {
      background: '#2d353b', foreground: '#d3c6aa', cursor: '#d3c6aa', selectionBackground: '#543a48',
      black: '#475258', red: '#e67e80', green: '#a7c080', yellow: '#dbbc7f',
      blue: '#7fbbb3', magenta: '#d699b6', cyan: '#83c092', white: '#d3c6aa',
      brightBlack: '#475258', brightRed: '#e67e80', brightGreen: '#a7c080', brightYellow: '#dbbc7f',
      brightBlue: '#7fbbb3', brightMagenta: '#d699b6', brightCyan: '#83c092', brightWhite: '#d3c6aa',
    },
  },
  'everforest-light': {
    name: 'Everforest Light',
    badge: 'light',
    vars: {
      '--bg-main': '#fdf6e3', '--bg-chrome': '#f4f0d9', '--bg-card': '#fefaf0',
      '--bg-card-hover': '#efebd4', '--bg-input': '#f4f0d9', '--bg-term': '#fdf6e3',
      '--border': '#e6e2cc', '--border-card': '#ddd8be', '--border-strong': '#c5c0a8',
      '--text': '#5c6a72', '--text-strong': '#3c474d', '--text-muted': '#829181',
      '--accent': '#8da101', '--accent-hover': '#728201',
    },
    term: {
      background: '#fdf6e3', foreground: '#5c6a72', cursor: '#5c6a72', selectionBackground: '#eaedc8',
      black: '#5c6a72', red: '#f85552', green: '#8da101', yellow: '#dfa000',
      blue: '#3a94c5', magenta: '#df69ba', cyan: '#35a77c', white: '#dfddc8',
      brightBlack: '#5c6a72', brightRed: '#f85552', brightGreen: '#8da101', brightYellow: '#dfa000',
      brightBlue: '#3a94c5', brightMagenta: '#df69ba', brightCyan: '#35a77c', brightWhite: '#dfddc8',
    },
  },
  'night-owl': {
    name: 'Night Owl',
    vars: {
      '--bg-main': '#011627', '--bg-chrome': '#01111d', '--bg-card': '#0b253a',
      '--bg-card-hover': '#12314a', '--bg-input': '#011220', '--bg-term': '#011627',
      '--border': '#0e293f', '--border-card': '#163854', '--border-strong': '#1d4769',
      '--text': '#d6deeb', '--text-strong': '#f1f5f9', '--text-muted': '#7f9cb5',
      '--accent': '#82aaff', '--accent-hover': '#5c8df6',
    },
    term: {
      background: '#011627', foreground: '#d6deeb', cursor: '#80a4c2', selectionBackground: '#1d3b53',
      black: '#011627', red: '#ef5350', green: '#22da6e', yellow: '#addb67',
      blue: '#82aaff', magenta: '#c792ea', cyan: '#21c7a8', white: '#ffffff',
      brightBlack: '#575656', brightRed: '#ef5350', brightGreen: '#22da6e', brightYellow: '#ffeb95',
      brightBlue: '#82aaff', brightMagenta: '#c792ea', brightCyan: '#7fdbca', brightWhite: '#ffffff',
    },
  },
  'light-owl': {
    name: 'Light Owl',
    badge: 'light',
    vars: {
      '--bg-main': '#fbfbfb', '--bg-chrome': '#f0f0f0', '--bg-card': '#ffffff',
      '--bg-card-hover': '#eef2f6', '--bg-input': '#f5f5f5', '--bg-term': '#fbfbfb',
      '--border': '#e2e8f0', '--border-card': '#d6dde6', '--border-strong': '#cbd5e1',
      '--text': '#403f53', '--text-strong': '#1e293b', '--text-muted': '#7a8181',
      '--accent': '#4876d6', '--accent-hover': '#3660ba',
    },
    term: {
      background: '#fbfbfb', foreground: '#403f53', cursor: '#90a7b2', selectionBackground: '#e0e0e0',
      black: '#403f53', red: '#de3d3b', green: '#08916a', yellow: '#daaa01',
      blue: '#288ed7', magenta: '#d6438a', cyan: '#2aa298', white: '#f0f0f0',
      brightBlack: '#403f53', brightRed: '#de3d3b', brightGreen: '#08916a', brightYellow: '#daaa01',
      brightBlue: '#288ed7', brightMagenta: '#d6438a', brightCyan: '#2aa298', brightWhite: '#f0f0f0',
    },
  },
  aura: {
    name: 'Aura',
    vars: {
      '--bg-main': '#15141b', '--bg-chrome': '#110f18', '--bg-card': '#1c1b22',
      '--bg-card-hover': '#262430', '--bg-input': '#121118', '--bg-term': '#15141b',
      '--border': '#25232e', '--border-card': '#2e2b3a', '--border-strong': '#3d375e',
      '--text': '#edecee', '--text-strong': '#ffffff', '--text-muted': '#8b87a0',
      '--accent': '#a277ff', '--accent-hover': '#8a5cf5',
    },
    term: {
      background: '#15141b', foreground: '#edecee', cursor: '#a277ff', selectionBackground: '#3d375e',
      black: '#110f18', red: '#ff6767', green: '#61ffca', yellow: '#ffca85',
      blue: '#a277ff', magenta: '#a277ff', cyan: '#61ffca', white: '#edecee',
      brightBlack: '#4d4d4d', brightRed: '#ff6767', brightGreen: '#61ffca', brightYellow: '#ffca85',
      brightBlue: '#a277ff', brightMagenta: '#a277ff', brightCyan: '#61ffca', brightWhite: '#edecee',
    },
  },
  'rose-pine': {
    name: 'Rosé Pine',
    vars: {
      '--bg-main': '#191724', '--bg-chrome': '#15131f', '--bg-card': '#1f1d2e',
      '--bg-card-hover': '#26233a', '--bg-input': '#161420', '--bg-term': '#191724',
      '--border': '#26233a', '--border-card': '#312e47', '--border-strong': '#403d52',
      '--text': '#e0def4', '--text-strong': '#f5f3ff', '--text-muted': '#908caa',
      '--accent': '#c4a7e7', '--accent-hover': '#a884d6',
    },
    term: {
      background: '#191724', foreground: '#e0def4', cursor: '#524f67', selectionBackground: '#403d52',
      black: '#26233a', red: '#eb6f92', green: '#31748f', yellow: '#f6c177',
      blue: '#9ccfd8', magenta: '#c4a7e7', cyan: '#ebbcba', white: '#e0def4',
      brightBlack: '#6e6a86', brightRed: '#eb6f92', brightGreen: '#31748f', brightYellow: '#f6c177',
      brightBlue: '#9ccfd8', brightMagenta: '#c4a7e7', brightCyan: '#ebbcba', brightWhite: '#e0def4',
    },
  },
  'rose-pine-moon': {
    name: 'Rosé Pine Moon',
    vars: {
      '--bg-main': '#232136', '--bg-chrome': '#1d1b2d', '--bg-card': '#2a273f',
      '--bg-card-hover': '#34304d', '--bg-input': '#1f1d30', '--bg-term': '#232136',
      '--border': '#312d4a', '--border-card': '#3e3a59', '--border-strong': '#4c476b',
      '--text': '#e0def4', '--text-strong': '#f5f3ff', '--text-muted': '#908caa',
      '--accent': '#c4a7e7', '--accent-hover': '#a884d6',
    },
    term: {
      background: '#232136', foreground: '#e0def4', cursor: '#56526e', selectionBackground: '#44415a',
      black: '#393552', red: '#eb6f92', green: '#3e8fb0', yellow: '#f6c177',
      blue: '#9ccfd8', magenta: '#c4a7e7', cyan: '#ea9a97', white: '#e0def4',
      brightBlack: '#6e6a86', brightRed: '#eb6f92', brightGreen: '#3e8fb0', brightYellow: '#f6c177',
      brightBlue: '#9ccfd8', brightMagenta: '#c4a7e7', brightCyan: '#ea9a97', brightWhite: '#e0def4',
    },
  },
  'rose-pine-dawn': {
    name: 'Rosé Pine Dawn',
    badge: 'light',
    vars: {
      '--bg-main': '#faf4ed', '--bg-chrome': '#f2e9e1', '--bg-card': '#fffaf3',
      '--bg-card-hover': '#f2e9de', '--bg-input': '#f2e9e1', '--bg-term': '#faf4ed',
      '--border': '#e8dfd5', '--border-card': '#dfdad9', '--border-strong': '#cecacd',
      '--text': '#575279', '--text-strong': '#28253a', '--text-muted': '#797593',
      '--accent': '#907aa9', '--accent-hover': '#76618e',
    },
    term: {
      background: '#faf4ed', foreground: '#575279', cursor: '#cecacd', selectionBackground: '#dfdad9',
      black: '#f2e9e1', red: '#b4637a', green: '#286983', yellow: '#ea9d34',
      blue: '#56949f', magenta: '#907aa9', cyan: '#d7827e', white: '#575279',
      brightBlack: '#9893a5', brightRed: '#b4637a', brightGreen: '#286983', brightYellow: '#ea9d34',
      brightBlue: '#56949f', brightMagenta: '#907aa9', brightCyan: '#d7827e', brightWhite: '#575279',
    },
  },
  cobalt2: {
    name: 'Cobalt2',
    vars: {
      '--bg-main': '#193549', '--bg-chrome': '#122738', '--bg-card': '#1f4662',
      '--bg-card-hover': '#255373', '--bg-input': '#152d40', '--bg-term': '#193549',
      '--border': '#214763', '--border-card': '#2a5678', '--border-strong': '#376c94',
      '--text': '#e1efff', '--text-strong': '#ffffff', '--text-muted': '#9bb8d3',
      '--accent': '#ffc600', '--accent-hover': '#e6b200',
    },
    term: {
      background: '#193549', foreground: '#ffffff', cursor: '#ffc600', selectionBackground: '#0050a4',
      black: '#000000', red: '#ff0000', green: '#3ad900', yellow: '#ffc600',
      blue: '#1478db', magenta: '#ff2c70', cyan: '#00c5c7', white: '#c7c7c7',
      brightBlack: '#808080', brightRed: '#ff628c', brightGreen: '#3ad900', brightYellow: '#ffc600',
      brightBlue: '#1478db', brightMagenta: '#ff2c70', brightCyan: '#80fcff', brightWhite: '#ffffff',
    },
  },
  'termix-green': {
    name: 'Termix Green',
    vars: {
      '--bg-main': '#141729', '--bg-chrome': '#111424', '--bg-card': '#1b2038',
      '--bg-card-hover': '#222845', '--bg-input': '#101322', '--bg-term': '#141729',
      '--border': '#1e243d', '--border-card': '#252c4a', '--border-strong': '#30395e',
      '--text': '#e6ebf5', '--text-strong': '#f5f7fc', '--text-muted': '#7e89a8',
      '--accent': '#00cc74', '--accent-hover': '#00b366',
    },
    term: {
      background: '#141729', foreground: '#00cc74', cursor: '#00cc74', selectionBackground: '#263354',
      black: '#1c2033', red: '#ff5c57', green: '#00cc74', yellow: '#f5c542',
      blue: '#57c7ff', magenta: '#ff6ac1', cyan: '#4ecdc4', white: '#d0d7e6',
      brightBlack: '#4a5578', brightRed: '#ff8a80', brightGreen: '#33e696', brightYellow: '#ffd97d',
      brightBlue: '#82d4ff', brightMagenta: '#ff92d0', brightCyan: '#7ee8df', brightWhite: '#ffffff',
    },
  },
  'termix-dark': {
    name: 'Termix Dark',
    vars: {
      '--bg-main': '#0e131f', '--bg-chrome': '#101521', '--bg-card': '#161c2c',
      '--bg-card-hover': '#1c2438', '--bg-input': '#0f1422', '--bg-term': '#0d1117',
      '--border': '#1a2133', '--border-card': '#1e2638', '--border-strong': '#27324b',
      '--text': '#e6ebf5', '--text-strong': '#eef2fa', '--text-muted': '#75819c',
      '--accent': '#2563eb', '--accent-hover': '#1d4ed8',
    },
    term: {
      background: '#0d1117', foreground: '#c9d1d9', cursor: '#34d399', selectionBackground: '#264f78',
      black: '#484f58', red: '#ff7b72', green: '#3fb950', yellow: '#d29922',
      blue: '#58a6ff', magenta: '#bc8cff', cyan: '#39c5cf', white: '#b1bac4',
      brightBlack: '#6e7681', brightRed: '#ffa198', brightGreen: '#56d364', brightYellow: '#e3b341',
      brightBlue: '#79c0ff', brightMagenta: '#d2a8ff', brightCyan: '#56d4dd', brightWhite: '#f0f6fc',
    },
  },
  midnight: {
    name: 'Midnight Blue',
    vars: {
      '--bg-main': '#0a0e1a', '--bg-chrome': '#0c1120', '--bg-card': '#12192e',
      '--bg-card-hover': '#192340', '--bg-input': '#0b1020', '--bg-term': '#090d16',
      '--border': '#172038', '--border-card': '#1b2642', '--border-strong': '#253459',
      '--text': '#e2e8f8', '--text-strong': '#f1f5ff', '--text-muted': '#6f7fa3',
      '--accent': '#3b82f6', '--accent-hover': '#2563eb',
    },
    term: {
      background: '#090d16', foreground: '#dbe4f7', cursor: '#60a5fa', selectionBackground: '#1e3a5f',
      black: '#1f2940', red: '#f87171', green: '#34d399', yellow: '#fbbf24',
      blue: '#60a5fa', magenta: '#c084fc', cyan: '#22d3ee', white: '#cbd5e1',
      brightBlack: '#475569', brightRed: '#fca5a5', brightGreen: '#6ee7b7', brightYellow: '#fde047',
      brightBlue: '#93c5fd', brightMagenta: '#d8b4fe', brightCyan: '#67e8f9', brightWhite: '#f8fafc',
    },
  },
  dracula: {
    name: 'Dracula',
    vars: {
      '--bg-main': '#1e1f29', '--bg-chrome': '#21222c', '--bg-card': '#282a36',
      '--bg-card-hover': '#313442', '--bg-input': '#191a21', '--bg-term': '#1e1f29',
      '--border': '#2e303e', '--border-card': '#343746', '--border-strong': '#44475a',
      '--text': '#f8f8f2', '--text-strong': '#ffffff', '--text-muted': '#96a0c2',
      '--accent': '#bd93f9', '--accent-hover': '#a778f5',
    },
    term: {
      background: '#1e1f29', foreground: '#f8f8f2', cursor: '#ff79c6', selectionBackground: '#44475a',
      black: '#21222c', red: '#ff5555', green: '#50fa7b', yellow: '#f1fa8c',
      blue: '#bd93f9', magenta: '#ff79c6', cyan: '#8be9fd', white: '#f8f8f2',
      brightBlack: '#6272a4', brightRed: '#ff6e6e', brightGreen: '#69ff94', brightYellow: '#ffffa5',
      brightBlue: '#d6acff', brightMagenta: '#ff92df', brightCyan: '#a4ffff', brightWhite: '#ffffff',
    },
  },
  'one-dark': {
    name: 'One Dark',
    vars: {
      '--bg-main': '#21252b', '--bg-chrome': '#1b1e23', '--bg-card': '#282c34',
      '--bg-card-hover': '#313640', '--bg-input': '#1d2026', '--bg-term': '#1e2227',
      '--border': '#2c313c', '--border-card': '#333842', '--border-strong': '#3e4451',
      '--text': '#abb2bf', '--text-strong': '#e6eaf0', '--text-muted': '#7f848e',
      '--accent': '#61afef', '--accent-hover': '#4b9be0',
    },
    term: {
      background: '#1e2227', foreground: '#abb2bf', cursor: '#61afef', selectionBackground: '#3e4451',
      black: '#282c34', red: '#e06c75', green: '#98c379', yellow: '#e5c07b',
      blue: '#61afef', magenta: '#c678dd', cyan: '#56b6c2', white: '#abb2bf',
      brightBlack: '#5c6370', brightRed: '#be5046', brightGreen: '#98c379', brightYellow: '#d19a66',
      brightBlue: '#61afef', brightMagenta: '#c678dd', brightCyan: '#56b6c2', brightWhite: '#ffffff',
    },
  },
  'tokyo-night': {
    name: 'Tokyo Night',
    vars: {
      '--bg-main': '#1a1b26', '--bg-chrome': '#16161e', '--bg-card': '#1f2335',
      '--bg-card-hover': '#292e42', '--bg-input': '#15161e', '--bg-term': '#16161e',
      '--border': '#24283b', '--border-card': '#292e42', '--border-strong': '#3b4261',
      '--text': '#c0caf5', '--text-strong': '#e0e7ff', '--text-muted': '#737aa2',
      '--accent': '#7aa2f7', '--accent-hover': '#5c8df6',
    },
    term: {
      background: '#16161e', foreground: '#c0caf5', cursor: '#7aa2f7', selectionBackground: '#33467c',
      black: '#15161e', red: '#f7768e', green: '#9ece6a', yellow: '#e0af68',
      blue: '#7aa2f7', magenta: '#bb9af7', cyan: '#7dcfff', white: '#a9b1d6',
      brightBlack: '#414868', brightRed: '#f7768e', brightGreen: '#9ece6a', brightYellow: '#e0af68',
      brightBlue: '#7aa2f7', brightMagenta: '#bb9af7', brightCyan: '#7dcfff', brightWhite: '#c0caf5',
    },
  },
  'solarized-dark': {
    name: 'Solarized Dark',
    vars: {
      '--bg-main': '#002b36', '--bg-chrome': '#00212b', '--bg-card': '#073642',
      '--bg-card-hover': '#0c4352', '--bg-input': '#001e26', '--bg-term': '#002b36',
      '--border': '#094352', '--border-card': '#0f4c5c', '--border-strong': '#215e6e',
      '--text': '#93a1a1', '--text-strong': '#eee8d5', '--text-muted': '#657b83',
      '--accent': '#268bd2', '--accent-hover': '#1c78b8',
    },
    term: {
      background: '#002b36', foreground: '#839496', cursor: '#2aa198', selectionBackground: '#073642',
      black: '#073642', red: '#dc322f', green: '#859900', yellow: '#b58900',
      blue: '#268bd2', magenta: '#d33682', cyan: '#2aa198', white: '#eee8d5',
      brightBlack: '#586e75', brightRed: '#cb4b16', brightGreen: '#586e75', brightYellow: '#657b83',
      brightBlue: '#839496', brightMagenta: '#6c71c4', brightCyan: '#93a1a1', brightWhite: '#fdf6e3',
    },
  },
  light: {
    name: 'Light',
    vars: {
      '--bg-main': '#f4f6fa', '--bg-chrome': '#eaeef5', '--bg-card': '#ffffff',
      '--bg-card-hover': '#f0f4fc', '--bg-input': '#f8fafc', '--bg-term': '#ffffff',
      '--border': '#dce3ef', '--border-card': '#d5dceb', '--border-strong': '#bcc7db',
      '--text': '#253046', '--text-strong': '#0f172a', '--text-muted': '#64748b',
      '--accent': '#2563eb', '--accent-hover': '#1d4ed8',
    },
    term: {
      background: '#ffffff', foreground: '#1e293b', cursor: '#2563eb', selectionBackground: '#bfdbfe',
      black: '#1e293b', red: '#dc2626', green: '#16a34a', yellow: '#ca8a04',
      blue: '#2563eb', magenta: '#9333ea', cyan: '#0891b2', white: '#64748b',
      brightBlack: '#475569', brightRed: '#ef4444', brightGreen: '#22c55e', brightYellow: '#eab308',
      brightBlue: '#3b82f6', brightMagenta: '#a855f7', brightCyan: '#06b6d4', brightWhite: '#0f172a',
    },
  },
};

const SHORTCUT_DEFS = [
  { id: 'newHost', label: '新建主机 / 快速连接', group: '主机', def: 'Ctrl+Shift+N' },
  { id: 'search', label: '聚焦搜索栏', group: '导航', def: 'Ctrl+Shift+F' },
  { id: 'navHosts', label: '切换到 Hosts', group: '导航', def: 'Ctrl+1' },
  { id: 'navSftp', label: '切换到 SFTP', group: '导航', def: 'Ctrl+2' },
  { id: 'navKeychain', label: '切换到 Keychain', group: '导航', def: 'Ctrl+3' },
  { id: 'navForwarding', label: '切换到 Port Forwarding', group: '导航', def: 'Ctrl+4' },
  { id: 'navSnippets', label: '切换到 Snippets', group: '导航', def: 'Ctrl+5' },
  { id: 'openSettings', label: '打开 Settings 设置', group: '导航', def: 'Ctrl+,' },
  { id: 'closeTab', label: '关闭当前会话标签', group: '会话', def: 'Ctrl+Shift+W' },
  { id: 'nextTab', label: '下一个会话标签', group: '会话', def: 'Ctrl+Tab' },
  { id: 'prevTab', label: '上一个会话标签', group: '会话', def: 'Ctrl+Shift+Tab' },
  { id: 'toggleSnippets', label: '展开/收起 Snippets 抽屉', group: '终端', def: 'Ctrl+Shift+S' },
  { id: 'copyTerm', label: '复制终端选中内容', group: '终端', def: 'Ctrl+Shift+C' },
  { id: 'pasteTerm', label: '粘贴到当前终端', group: '终端', def: 'Ctrl+Shift+V' },
  { id: 'fontInc', label: '增大终端字体', group: '外观', def: 'Ctrl+=' },
  { id: 'fontDec', label: '减小终端字体', group: '外观', def: 'Ctrl+-' },
  { id: 'fontReset', label: '重置终端字体大小', group: '外观', def: 'Ctrl+0' },
];

const DEFAULT_SHORTCUTS = Object.fromEntries(SHORTCUT_DEFS.map(d => [d.id, d.def]));
const appSettings = {
  lang: 'zh-CN',
  theme: 'termix-green',
  termFg: '', // 空字符串 = 跟随主题
  localShell: runtimePlatform.default_shell,
  fontSize: 14,
  fontFamily: isMac()
    ? '"SF Mono", Menlo, Monaco, Consolas, monospace'
    : 'Cascadia Mono, "SF Mono", Menlo, Consolas, "Courier New", monospace',
  cursorStyle: 'block',
  cursorBlink: true,
  scrollback: 5000,
  autoCopySelect: false,
  autoReconnect: false,
  autoCheckUpdate: true,
  ignoredVersion: '',
  shortcuts: { ...DEFAULT_SHORTCUTS },
};

function getEffectiveTermTheme() {
  const base = getCurrentTheme().term;
  return appSettings.termFg ? { ...base, foreground: appSettings.termFg } : base;
}

function getCurrentTheme() {
  return THEMES[appSettings.theme] || THEMES['termix-green'];
}

function saveSetting(key, value) {
  const str = typeof value === 'string' ? value : JSON.stringify(value);
  invoke('settings_set', { key, value: str }).catch(() => {});
}

function applyAppearance() {
  const theme = getCurrentTheme();
  const root = document.documentElement;
  Object.entries(theme.vars).forEach(([k, v]) => root.style.setProperty(k, v));

  const effTerm = getEffectiveTermTheme();
  sessions.forEach(s => {
    s.term.options.fontSize = appSettings.fontSize;
    s.term.options.fontFamily = appSettings.fontFamily;
    s.term.options.cursorStyle = appSettings.cursorStyle;
    s.term.options.cursorBlink = appSettings.cursorBlink;
    s.term.options.scrollback = appSettings.scrollback;
    s.term.options.theme = effTerm;
    if (s.holder.classList.contains('visible')) s.fit.fit();
  });

  const pv = $('term-preview');
  if (pv) {
    pv.style.fontSize = `${appSettings.fontSize}px`;
    pv.style.fontFamily = appSettings.fontFamily;
    pv.style.background = effTerm.background;
    pv.style.color = effTerm.foreground;
    pv.innerHTML =
      `<span style="color:${effTerm.green}">[root@termix ~]#</span> ls -la --color=auto\n` +
      `<span style="color:${effTerm.blue}">drwxr-xr-x</span>  4 root root  4096 Dec 24 13:37 <span style="color:${effTerm.blue}">config/</span>\n` +
      `<span style="color:${effTerm.yellow}">-rwxr-xr-x</span>  1 root root  8192 Dec 24 13:37 <span style="color:${effTerm.green}">deploy.sh</span>\n` +
      `<span style="color:${effTerm.foreground}">-rw-r--r--</span>  1 root root  2048 Dec 24 13:37 <span style="color:${effTerm.cyan}">README.md</span>`;
  }

  if (typeof renderTermSidebarThemes === 'function') renderTermSidebarThemes();
  if (typeof syncTermSidebarFontControls === 'function') syncTermSidebarFontControls();
}

async function loadSettings() {
  try {
    const info = await invoke('platform_info');
    if (info && info.os) runtimePlatform = { ...runtimePlatform, ...info };
  } catch (e) {}
  appSettings.localShell = runtimePlatform.default_shell;
  try {
    const all = await invoke('settings_get_all');
    if (all.lang && window.I18N_DICTS?.[all.lang]) appSettings.lang = all.lang;
    window.currentLang = appSettings.lang;
    window.applyI18n?.();
    if (all.theme && THEMES[all.theme]) appSettings.theme = all.theme;
    if (all.termFg != null) appSettings.termFg = all.termFg;
    if (all.localShell) appSettings.localShell = all.localShell;
    if (all.fontSize) appSettings.fontSize = Math.max(10, Math.min(24, parseInt(all.fontSize, 10) || 14));
    if (all.fontFamily) appSettings.fontFamily = all.fontFamily;
    if (all.cursorStyle) appSettings.cursorStyle = all.cursorStyle;
    if (all.cursorBlink != null) appSettings.cursorBlink = all.cursorBlink !== 'false';
    if (all.scrollback) appSettings.scrollback = Math.max(500, Math.min(50000, parseInt(all.scrollback, 10) || 5000));
    if (all.autoCopySelect != null) appSettings.autoCopySelect = all.autoCopySelect === 'true';
    if (all.autoReconnect != null) appSettings.autoReconnect = all.autoReconnect === 'true';
    if (all.autoCheckUpdate != null) appSettings.autoCheckUpdate = all.autoCheckUpdate !== 'false';
    if (all.ignoredVersion != null) appSettings.ignoredVersion = all.ignoredVersion;
    if (all.highlightEnabled != null) highlightEnabled = all.highlightEnabled === 'true';
    if (all.qcVisible != null) qcVisible = all.qcVisible !== 'false';
    if (all.tsOpen != null) tsOpen = all.tsOpen === 'true';
    if (all.tsActiveTab) tsActiveTab = all.tsActiveTab;
    if (all.hostMeta) {
      try {
        const parsed = JSON.parse(all.hostMeta);
        if (parsed && typeof parsed === 'object') hostMeta = parsed;
      } catch (e) {}
    }
    if (all.sidebarWidth) {
      const w = parseInt(all.sidebarWidth, 10);
      if (Number.isFinite(w)) sidebarWidth = Math.max(220, Math.min(560, w));
    }
    if (all.sftpFollowCwd != null) sftpFollowCwd = all.sftpFollowCwd !== 'false';
    if (all.cmdHistory) {
      try {
        const parsed = JSON.parse(all.cmdHistory);
        if (Array.isArray(parsed)) cmdHistory = parsed.slice(0, 500);
      } catch (e) {}
    }
    if (all.workspaceTemplates) {
      try {
        const parsed = JSON.parse(all.workspaceTemplates);
        if (Array.isArray(parsed)) savedWorkspaceTemplates = parsed;
      } catch (e) {}
    }
    if (all.lastWorkspaceSnapshot) {
      try {
        const parsed = JSON.parse(all.lastWorkspaceSnapshot);
        if (parsed && Array.isArray(parsed.panes) && parsed.panes.length >= 2) {
          lastWorkspaceSnapshot = parsed;
        }
      } catch (e) {}
    }
    if (all.shortcuts) {
      const parsed = JSON.parse(all.shortcuts);
      let migrated = false;
      // 迁移与终端 readline 冲突的旧默认快捷键：Ctrl+W（删词）、Ctrl+K（删至行尾）
      if (parsed.closeTab === 'Ctrl+W') { parsed.closeTab = 'Ctrl+Shift+W'; migrated = true; }
      if (parsed.search === 'Ctrl+K') { parsed.search = 'Ctrl+Shift+F'; migrated = true; }
      appSettings.shortcuts = { ...DEFAULT_SHORTCUTS, ...parsed };
      if (migrated) saveSetting('shortcuts', appSettings.shortcuts);
    }
  } catch (e) {}
  applyPlatformUI();
  applyAppearance();
}

let recordingShortcutId = null;
function renderSettingsView() {
  // Themes
  const tg = $('theme-grid');
  tg.innerHTML = '';
  Object.entries(THEMES).forEach(([id, t]) => {
    const btn = document.createElement('button');
    btn.className = 'theme-card' + (appSettings.theme === id ? ' active' : '');
    btn.innerHTML =
      `<div class="theme-swatch">` +
      `<div class="theme-swatch-side" style="background:${t.vars['--bg-chrome']}"></div>` +
      `<div class="theme-swatch-main" style="background:${t.vars['--bg-main']}">` +
      `<div class="theme-swatch-bar" style="background:${t.vars['--bg-card']}"></div>` +
      `<div class="theme-swatch-accent" style="background:${t.vars['--accent']}"></div>` +
      `</div></div>` +
      `<div class="theme-card-name">${escapeHtml(t.name)}</div>`;
    btn.addEventListener('click', () => {
      appSettings.theme = id;
      saveSetting('theme', id);
      applyAppearance();
      renderSettingsView();
    });
    tg.appendChild(btn);
  });

  // Language & Terminal controls
  if ($('set-lang')) $('set-lang').value = appSettings.lang || 'zh-CN';
  populateLocalShellOptions();
  if (typeof syncUpdateSettingsUI === 'function') syncUpdateSettingsUI();
  if (typeof refreshVaultStatus === 'function') refreshVaultStatus();
  $('set-font-size').value = appSettings.fontSize;
  $('set-font-size-val').textContent = `${appSettings.fontSize}px`;
  $('set-font-family').value = appSettings.fontFamily;
  $('set-term-fg').value = appSettings.termFg || getCurrentTheme().term.foreground;
  $('set-cursor-style').value = appSettings.cursorStyle;
  $('set-cursor-blink').checked = appSettings.cursorBlink;
  $('set-scrollback').value = appSettings.scrollback;
  if ($('set-auto-copy')) $('set-auto-copy').checked = !!appSettings.autoCopySelect;
  if ($('set-auto-reconnect')) $('set-auto-reconnect').checked = !!appSettings.autoReconnect;

  // Shortcuts table
  const tb = $('shortcuts-tbody');
  tb.innerHTML = '';
  SHORTCUT_DEFS.forEach(def => {
    const cur = appSettings.shortcuts[def.id] || def.def;
    const tr = document.createElement('tr');
    tr.innerHTML =
      `<td>${escapeHtml(def.label)}</td>` +
      `<td><span class="pill">${escapeHtml(def.group)}</span></td>` +
      `<td><button class="shortcut-key-btn${recordingShortcutId === def.id ? ' recording' : ''}">${recordingShortcutId === def.id ? '请按下快捷键…' : escapeHtml(formatShortcutLabel(cur))}</button></td>` +
      `<td><button class="card-btn act-reset">重置</button></td>`;
    tr.querySelector('.shortcut-key-btn').addEventListener('click', () => {
      recordingShortcutId = recordingShortcutId === def.id ? null : def.id;
      renderSettingsView();
    });
    tr.querySelector('.act-reset').addEventListener('click', () => {
      appSettings.shortcuts[def.id] = def.def;
      saveSetting('shortcuts', appSettings.shortcuts);
      renderSettingsView();
    });
    tb.appendChild(tr);
  });
  applyAppearance();
  refreshTermLogUI();
}

$('set-lang')?.addEventListener('change', e => {
  appSettings.lang = e.target.value;
  window.currentLang = appSettings.lang;
  saveSetting('lang', appSettings.lang);
  window.applyI18n?.();
  renderSettingsView();
  refreshHosts();
  showToast(appSettings.lang === 'en-US' ? 'Language switched to English' : '已切换为简体中文', 'info');
});
$('set-local-shell')?.addEventListener('change', e => {
  appSettings.localShell = e.target.value;
  saveSetting('localShell', appSettings.localShell);
  showToast(`本地默认终端已设为 ${localShellLabel(appSettings.localShell)}`, 'info');
});
$('set-font-size').addEventListener('input', e => {
  appSettings.fontSize = parseInt(e.target.value, 10) || 14;
  $('set-font-size-val').textContent = `${appSettings.fontSize}px`;
  saveSetting('fontSize', String(appSettings.fontSize));
  applyAppearance();
});
$('set-font-family').addEventListener('change', e => {
  appSettings.fontFamily = e.target.value;
  saveSetting('fontFamily', appSettings.fontFamily);
  applyAppearance();
});
$('set-term-fg')?.addEventListener('input', e => {
  appSettings.termFg = e.target.value;
  saveSetting('termFg', appSettings.termFg);
  applyAppearance();
});
$('btn-reset-fg')?.addEventListener('click', () => {
  appSettings.termFg = '';
  saveSetting('termFg', '');
  $('set-term-fg').value = getCurrentTheme().term.foreground;
  applyAppearance();
  showToast('终端文字颜色已恢复跟随主题', 'info');
});
$('set-cursor-style').addEventListener('change', e => {
  appSettings.cursorStyle = e.target.value;
  saveSetting('cursorStyle', appSettings.cursorStyle);
  applyAppearance();
});
$('set-cursor-blink').addEventListener('change', e => {
  appSettings.cursorBlink = e.target.checked;
  saveSetting('cursorBlink', String(appSettings.cursorBlink));
  applyAppearance();
});
$('set-scrollback').addEventListener('change', e => {
  appSettings.scrollback = Math.max(500, Math.min(50000, parseInt(e.target.value, 10) || 5000));
  saveSetting('scrollback', String(appSettings.scrollback));
  applyAppearance();
});
$('btn-reset-shortcuts').addEventListener('click', () => {
  appSettings.shortcuts = { ...DEFAULT_SHORTCUTS };
  saveSetting('shortcuts', appSettings.shortcuts);
  recordingShortcutId = null;
  renderSettingsView();
  showToast('已恢复全部默认快捷键', 'info');
});

function eventToCombo(e) {
  const parts = [];
  if (e.ctrlKey || e.metaKey) parts.push('Ctrl');
  if (e.shiftKey) parts.push('Shift');
  if (e.altKey) parts.push('Alt');
  let key = e.key;
  if (key === 'Control' || key === 'Shift' || key === 'Alt' || key === 'Meta') return null;
  if (key === ' ') key = 'Space';
  else if (key === '+') key = '=';
  else if (key.length === 1) key = key.toUpperCase();
  parts.push(key);
  return parts.join('+');
}

function adjustFontSize(delta, exact) {
  appSettings.fontSize = exact != null ? exact : Math.max(10, Math.min(24, appSettings.fontSize + delta));
  saveSetting('fontSize', String(appSettings.fontSize));
  applyAppearance();
  if ($('settings-view').classList.contains('active')) {
    $('set-font-size').value = appSettings.fontSize;
    $('set-font-size-val').textContent = `${appSettings.fontSize}px`;
  }
  showToast(`字体大小: ${appSettings.fontSize}px`, 'info');
}

function cycleTab(dir) {
  const ids = [...sessions.keys()];
  if (!ids.length) return;
  const idx = Math.max(0, ids.indexOf(activeSessionId));
  activateSession(ids[(idx + dir + ids.length) % ids.length]);
}

document.addEventListener('keydown', async e => {
  if (recordingShortcutId) {
    if (e.key === 'Escape') {
      recordingShortcutId = null;
      renderSettingsView();
      return;
    }
    const combo = eventToCombo(e);
    if (!combo) return;
    e.preventDefault();
    e.stopPropagation();
    appSettings.shortcuts[recordingShortcutId] = combo;
    saveSetting('shortcuts', appSettings.shortcuts);
    recordingShortcutId = null;
    renderSettingsView();
    showToast(`快捷键已设置为 ${combo}`, 'info');
    return;
  }

  const combo = eventToCombo(e);
  if (!combo) return;
  // 处于终端视图时，始终放行物理 Ctrl+W（删词）/ Ctrl+K（删至行尾）给远端 Shell
  const inTerm = $('term-view').classList.contains('active');
  const lk = (e.key || '').toLowerCase();
  if (inTerm && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && (lk === 'w' || lk === 'k')) return;
  const sc = appSettings.shortcuts;
  const match = id => sc[id] && sc[id].toLowerCase() === combo.toLowerCase();

  if (match('newHost')) { e.preventDefault(); openModalForNew(); }
  else if (
    ((e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey && lk === 'p') ||
    ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && lk === 'k' && !inTerm)
  ) {
    e.preventDefault();
    openQuickPalette();
  }
  else if (e.ctrlKey && e.shiftKey && !e.altKey && lk === 'r' && inTerm && activeSessionId && sessions.has(activeSessionId)) {
    e.preventDefault();
    openCmdHistoryPopup();
  }
  else if (e.ctrlKey && e.shiftKey && !e.altKey && lk === 't' && !e.target?.closest?.('input, textarea, select')) {
    e.preventDefault();
    reopenLastClosedSession();
  }
  else if (match('search')) {
    e.preventDefault();
    if (inTerm && activeSessionId && sessions.has(activeSessionId)) {
      openTermFindBar();
    } else {
      switchView('hosts');
      setTimeout(() => $('search-input').focus(), 30);
    }
  }
  else if (match('navHosts')) { e.preventDefault(); switchView('hosts'); }
  else if (match('navSftp')) { e.preventDefault(); switchView('sftp'); }
  else if (match('navKeychain')) { e.preventDefault(); switchView('keychain'); }
  else if (match('navForwarding')) { e.preventDefault(); switchView('forwarding'); }
  else if (match('navSnippets')) { e.preventDefault(); switchView('snippets'); }
  else if (match('openSettings')) { e.preventDefault(); switchView('settings'); }
  else if (match('closeTab') && activeSessionId && $('term-view').classList.contains('active')) { e.preventDefault(); closeSession(activeSessionId); }
  else if (match('nextTab') && sessions.size > 1) { e.preventDefault(); cycleTab(1); }
  else if (match('prevTab') && sessions.size > 1) { e.preventDefault(); cycleTab(-1); }
  else if (match('toggleSnippets') && $('term-view').classList.contains('active')) { e.preventDefault(); $('btn-term-snippets').click(); }
  else if (match('fontInc')) { e.preventDefault(); adjustFontSize(1); }
  else if (match('fontDec')) { e.preventDefault(); adjustFontSize(-1); }
  else if (match('fontReset')) { e.preventDefault(); adjustFontSize(0, 14); }
  else if (match('copyTerm') && activeSessionId && $('term-view').classList.contains('active')) {
    const sel = sessions.get(activeSessionId)?.term.getSelection();
    if (sel) { e.preventDefault(); writeClipboardText(sel); showToast('已复制选中文本', 'info'); }
  }
  else if (match('pasteTerm') && activeSessionId && $('term-view').classList.contains('active')) {
    e.preventDefault();
    const source = activeSessionId;
    const text = await readClipboardText();
    if (text && source === activeSessionId) await pasteTextToTerminal(source, text);
  }
}, true);

/* ================= 终端右侧栏（Themes & Font / Snippets / History） ================= */
let tsOpen = false;
let tsActiveTab = 'themes'; // 'sftp' | 'themes' | 'snippets' | 'history'
let tsFontSubOpen = false;
let sidebarWidth = null;

function syncTermSidebarState() {
  const sidebar = $('term-sidebar');
  if (!sidebar) return;
  sidebar.hidden = !tsOpen;
  sidebar.classList?.toggle?.('ts-wide', tsOpen && tsActiveTab === 'sftp');
  if (sidebar.style) {
    sidebar.style.width = (tsOpen && sidebarWidth) ? `${sidebarWidth}px` : '';
  }
  $('btn-term-sftp')?.classList.toggle('active', tsOpen && tsActiveTab === 'sftp');
  $('btn-term-theme')?.classList.toggle('active', tsOpen && tsActiveTab === 'themes');
  $('btn-topbar-sidebar')?.classList.toggle('active', tsOpen);

  document.querySelectorAll('.ts-tab-btn').forEach(btn => {
    btn.classList.toggle('active', btn.dataset.tsTab === tsActiveTab);
  });

  ['sftp', 'themes', 'snippets', 'history'].forEach(tab => {
    const panel = $(`ts-panel-${tab}`);
    if (panel) panel.hidden = tab !== tsActiveTab;
  });

  if (tsOpen) {
    if (tsActiveTab === 'sftp') {
      syncTermSidebarSftp();
    } else if (tsActiveTab === 'themes') {
      $('ts-themes-main').hidden = tsFontSubOpen;
      $('ts-font-view').hidden = !tsFontSubOpen;
      renderTermSidebarThemes();
      syncTermSidebarFontControls();
    } else if (tsActiveTab === 'snippets') {
      renderTermSidebarSnippets();
    } else if (tsActiveTab === 'history') {
      renderTermSidebarHistory();
    }
  }
}

function toggleTermSidebar(targetTab) {
  if (targetTab && (!tsOpen || tsActiveTab !== targetTab)) {
    tsOpen = true;
    tsActiveTab = targetTab;
    tsFontSubOpen = false;
  } else {
    tsOpen = !tsOpen;
  }
  saveSetting('tsOpen', String(tsOpen));
  saveSetting('tsActiveTab', tsActiveTab);
  syncTermSidebarState();
  requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
}

function renderTermSidebarThemes() {
  const listEl = $('ts-theme-list');
  if (!listEl) return;
  listEl.innerHTML = '';
  Object.entries(THEMES).forEach(([id, t]) => {
    const isActive = appSettings.theme === id;
    const trm = t.term;
    const subText = isActive ? '∞' : (t.badge || '');
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'ts-theme-item' + (isActive ? ' active' : '');
    btn.innerHTML =
      `<div class="ts-theme-preview" style="background:${trm.background};border-color:${isActive ? t.vars['--accent'] : 'rgba(128,128,128,0.22)'}">` +
      `<div class="ts-prev-row"><span class="ts-bar" style="background:${trm.foreground};opacity:.9;width:44%"></span><span class="ts-bar" style="background:${trm.brightBlack};opacity:.7;width:30%"></span></div>` +
      `<div class="ts-prev-row"><span class="ts-bar" style="background:${trm.green};width:52%"></span><span class="ts-bar" style="background:${trm.blue};opacity:.85;width:24%"></span></div>` +
      `<div class="ts-prev-row"><span class="ts-bar" style="background:${trm.foreground};opacity:.65;width:28%"></span><span class="ts-bar" style="background:${trm.yellow};opacity:.85;width:18%"></span><span class="ts-cursor" style="background:${trm.cursor || trm.foreground}"></span></div>` +
      `</div>` +
      `<div class="ts-theme-meta">` +
      `<div class="ts-theme-name">${escapeHtml(t.name)}</div>` +
      (subText ? `<div class="ts-theme-sub">${escapeHtml(subText)}</div>` : '') +
      `</div>`;
    btn.addEventListener('click', () => {
      appSettings.theme = id;
      saveSetting('theme', id);
      applyAppearance();
      if ($('settings-view')?.classList.contains('active')) renderSettingsView();
    });
    listEl.appendChild(btn);
  });
}

function syncTermSidebarFontControls() {
  const ff = $('ts-font-family');
  if (ff) ff.value = appSettings.fontFamily;
  const fs = $('ts-font-size');
  if (fs) fs.value = appSettings.fontSize;
  const fsv = $('ts-font-size-val');
  if (fsv) fsv.textContent = `${appSettings.fontSize}px`;
  const fg = $('ts-term-fg');
  if (fg) fg.value = appSettings.termFg || getCurrentTheme().term.foreground;
  const cs = $('ts-cursor-style');
  if (cs) cs.value = appSettings.cursorStyle;
  const cb = $('ts-cursor-blink');
  if (cb) cb.checked = appSettings.cursorBlink;
}

async function renderTermSidebarSnippets() {
  const listEl = $('ts-snippet-list');
  if (!listEl) return;
  const q = ($('ts-snippet-search')?.value || '').trim().toLowerCase();
  listEl.innerHTML = '';
  try {
    const items = await invoke('snippet_list');
    const filtered = items.filter(it =>
      !q || `${it.label} ${it.command} ${it.group_name || ''}`.toLowerCase().includes(q)
    );
    if (!filtered.length) {
      listEl.innerHTML = '<div class="ts-empty">暂无匹配命令片段</div>';
      return;
    }
    filtered.forEach(sn => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'drawer-item';
      btn.title = '左键运行 / 右键填入';
      btn.innerHTML = `<div class="dn">${escapeHtml(sn.label)}</div><div class="dc">${escapeHtml(sn.command)}</div>`;
      btn.addEventListener('click', () => runSnippetWithVars(sn.command, { exec: true, title: sn.label }));
      btn.addEventListener('contextmenu', e => {
        e.preventDefault();
        runSnippetWithVars(sn.command, { exec: false, title: sn.label });
      });
      listEl.appendChild(btn);
    });
  } catch (err) {
    listEl.innerHTML = `<div class="ts-empty" style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

async function renderTermSidebarHistory() {
  const listEl = $('ts-history-list');
  if (!listEl) return;
  listEl.innerHTML = '';
  try {
    const items = await invoke('logs_list', { limit: 60 });
    if (!items.length) {
      listEl.innerHTML = '<div class="ts-empty">暂无历史记录</div>';
      return;
    }
    items.forEach(l => {
      const row = document.createElement('div');
      row.className = 'ts-log-item';
      row.innerHTML =
        `<div class="ts-log-top"><span class="pill ${escapeHtml(l.level)}">${escapeHtml(l.level.toUpperCase())}</span><span class="mono">${escapeHtml(formatTime(l.ts))}</span></div>` +
        `<div class="ts-log-target mono">${escapeHtml(l.target || '')}</div>` +
        `<div class="ts-log-msg">${escapeHtml(l.message)}</div>`;
      listEl.appendChild(row);
    });
  } catch (err) {
    listEl.innerHTML = `<div class="ts-empty" style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

$('btn-topbar-sidebar')?.addEventListener('click', () => toggleTermSidebar());
$('btn-term-sftp')?.addEventListener('click', () => toggleTermSidebar('sftp'));
$('btn-term-theme')?.addEventListener('click', () => toggleTermSidebar('themes'));
$('ts-close-btn')?.addEventListener('click', () => {
  tsOpen = false;
  saveSetting('tsOpen', 'false');
  syncTermSidebarState();
  requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
});
document.querySelectorAll('.ts-tab-btn').forEach(btn => {
  btn.addEventListener('click', () => {
    tsActiveTab = btn.dataset.tsTab;
    tsFontSubOpen = false;
    saveSetting('tsActiveTab', tsActiveTab);
    syncTermSidebarState();
    requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
  });
});

/* ================= 终端侧边 SFTP 文件管理器 & 远程文件在线编辑器 ================= */
let sftpFollowCwd = true;
let tsSftpRevision = 0;
let tsSftpDirectory = null;
let tsSftpEntries = [];
let tsSftpSelectedName = null;
let tsSftpLastHostId = null;
const tsSftpHostPaths = new Map(); // hostId -> last dir path

function parseOsc7Path(data) {
  const raw = String(data || '').trim();
  if (!raw || raw.includes('\0')) return null;
  let pathPart = null;
  if (raw.toLowerCase().startsWith('file://')) {
    const rest = raw.slice(7);
    const slashIdx = rest.indexOf('/');
    if (slashIdx === -1) return null;
    pathPart = rest.slice(slashIdx);
  } else {
    return null;
  }
  try {
    const decoded = decodeURIComponent(pathPart);
    if (!decoded.startsWith('/') || /[\0-\x1f\x7f]/.test(decoded)) return null;
    return decoded.length > 1 ? decoded.replace(/\/+$/, '') : '/';
  } catch (e) {
    return null;
  }
}

function getActiveSftpHost() {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  if (!sess || sess.disconnected || sess.manualClose) return null;
  if (sess.meta?.kind !== 'saved' || !sess.meta?.host?.id || sess.meta?.interactiveOnly) return null;
  const latest = getLatestHost(sess.meta.host.id) || sess.meta.host;
  return {
    id: latest.id,
    label: latest.label || `${latest.username || 'root'}@${latest.hostname}`,
    host: latest,
  };
}

function setTsSftpControlsDisabled(disabled) {
  ['ts-sftp-home', 'ts-sftp-up', 'ts-sftp-refresh', 'ts-sftp-path', 'ts-sftp-upload', 'ts-sftp-mkdir', 'ts-sftp-newfile', 'ts-sftp-filter'].forEach(id => {
    const el = $(id);
    if (el) el.disabled = !!disabled;
  });
}

function invalidateTsSftp() {
  tsSftpDirectory = null;
  return ++tsSftpRevision;
}

function isCurrentTsDir(dir) {
  const active = getActiveSftpHost();
  return !!dir && dir === tsSftpDirectory && !!active && active.id === dir.hostId;
}

function syncTermSidebarSftp(forceReload = false) {
  const hostEl = $('ts-sftp-host');
  const listEl = $('ts-sftp-list');
  const statusEl = $('ts-sftp-status');
  const pathEl = $('ts-sftp-path');
  if (!listEl) return;

  const active = getActiveSftpHost();
  if (!active) {
    invalidateTsSftp();
    tsSftpLastHostId = null;
    tsSftpEntries = [];
    if (hostEl) hostEl.textContent = '不支持侧边 SFTP';
    if (pathEl) pathEl.value = '';
    if (statusEl) statusEl.textContent = '仅对已保存 SSH 主机可用';
    setTsSftpControlsDisabled(true);
    listEl.innerHTML = '<div class="ts-empty">请切换到已连接的 SSH 主机会话以浏览和编辑远程文件</div>';
    return;
  }

  setTsSftpControlsDisabled(false);
  $('ts-sftp-follow')?.classList.toggle('active', sftpFollowCwd);
  if (hostEl) {
    hostEl.textContent = active.label;
    hostEl.title = `${active.host.username || 'root'}@${active.host.hostname}:${active.host.port || 22}`;
  }
  if (!forceReload && tsSftpLastHostId === active.id && tsSftpDirectory?.hostId === active.id) {
    const curCwd = sessions.get(activeSessionId)?.cwd;
    if (sftpFollowCwd && curCwd && tsSftpDirectory.path !== curCwd) {
      tsSftpLoadDir(curCwd, active);
    }
    return;
  }
  tsSftpLastHostId = active.id;
  const curCwd = sftpFollowCwd ? sessions.get(activeSessionId)?.cwd : null;
  const target = curCwd || tsSftpHostPaths.get(active.id) || '~';
  tsSftpLoadDir(target, active);
}

function joinRemotePath(baseDir, name) {
  const base = String(baseDir || '/');
  return (base === '/' ? '' : base.replace(/\/+$/, '')) + '/' + name;
}

function renderTsSftpEntries() {
  const listEl = $('ts-sftp-list');
  if (!listEl || !tsSftpDirectory) return;
  const dir = tsSftpDirectory;
  const q = ($('ts-sftp-filter')?.value || '').trim().toLowerCase();
  const filtered = tsSftpEntries.filter(en => !q || en.name.toLowerCase().includes(q));
  listEl.innerHTML = '';
  if (!filtered.length) {
    listEl.innerHTML = `<div class="ts-empty">${q ? '无匹配文件' : '目录为空（可拖入文件上传）'}</div>`;
    return;
  }
  const activeHost = getActiveSftpHost();
  const hostLabel = activeHost?.label || `Host #${dir.hostId}`;
  filtered.forEach(en => {
    const fullPath = joinRemotePath(dir.path, en.name);
    const row = document.createElement('div');
    row.className = 'ts-sftp-row' + (en.is_dir ? ' dir' : ' file') + (tsSftpSelectedName === en.name ? ' selected' : '');
    row.title = `${fullPath}\n${en.perm || ''}${en.is_dir ? '' : ` · ${formatBytes(en.size)}`}${en.mtime ? ` · ${formatTime(en.mtime)}` : ''}\n${en.is_dir ? '双击进入目录' : '双击在线编辑'}（右键更多操作）`;
    row.innerHTML =
      `<span class="ts-sftp-ico">${en.is_dir ? '📁' : '📄'}</span>` +
      `<span class="ts-sftp-name">${escapeHtml(en.name)}</span>` +
      (en.is_dir ? '' : `<span class="ts-sftp-size mono">${escapeHtml(formatBytes(en.size))}</span>`) +
      `<span class="ts-sftp-acts">` +
      (en.is_dir
        ? `<button type="button" class="ts-sftp-act act-cd" title="在终端 cd 到此目录">›_</button>`
        : `<button type="button" class="ts-sftp-act act-edit" title="在线编辑">✎</button><button type="button" class="ts-sftp-act act-dl" title="下载">↓</button>`) +
      `<button type="button" class="ts-sftp-act act-rn" title="重命名">Aa</button>` +
      `<button type="button" class="ts-sftp-act danger act-rm" title="删除">×</button>` +
      `</span>`;

    row.addEventListener('click', () => {
      tsSftpSelectedName = en.name;
      listEl.querySelectorAll('.ts-sftp-row').forEach(el => el.classList.remove('selected'));
      row.classList.add('selected');
    });
    row.addEventListener('dblclick', e => {
      if (e.target.closest?.('button')) return;
      if (!isCurrentTsDir(dir)) return showToast('目录已变化，请刷新后重试');
      if (en.is_dir) tsSftpLoadDir(fullPath);
      else openRemoteEditor({ hostId: dir.hostId, hostLabel, path: fullPath });
    });
    row.querySelector('.act-cd')?.addEventListener('click', e => {
      e.stopPropagation();
      if (!activeSessionId) return;
      sendTerminalInput(activeSessionId, `cd ${shQuote(fullPath)}\n`);
      sessions.get(activeSessionId)?.term.focus();
    });
    row.querySelector('.act-edit')?.addEventListener('click', e => {
      e.stopPropagation();
      if (!isCurrentTsDir(dir)) return showToast('目录已变化，请刷新后重试');
      openRemoteEditor({ hostId: dir.hostId, hostLabel, path: fullPath });
    });
    row.querySelector('.act-dl')?.addEventListener('click', async e => {
      e.stopPropagation();
      if (!isCurrentTsDir(dir)) return showToast('目录已变化，请刷新后重试');
      const transferId = newSftpTransferId('down', en.name, en.size || 0);
      showToast(`正在下载 ${en.name} …`, 'info');
      try {
        const dl = await invoke('sftp_download', { hostId: dir.hostId, remotePath: fullPath, filename: en.name, transferId });
        updateSftpTransfer(transferId, { state: 'done', done: dl.bytes, total: dl.bytes });
        showToast(`已下载：${dl.path} (${formatBytes(dl.bytes)})`, 'info');
      } catch (err) {
        updateSftpTransfer(transferId, { state: String(err).includes('取消') ? 'cancelled' : 'error' });
        showToast(`下载失败: ${err}`);
      }
    });
    row.querySelector('.act-rn')?.addEventListener('click', e => {
      e.stopPropagation();
      openTsSftpRenameModal(dir, en, fullPath);
    });
    row.querySelector('.act-rm')?.addEventListener('click', async e => {
      e.stopPropagation();
      await removeTsSftpEntry(dir, en, fullPath, hostLabel);
    });
    row.addEventListener('contextmenu', e => {
      e.preventDefault();
      e.stopPropagation();
      showTsSftpCtxMenu(e, dir, en, fullPath, hostLabel);
    });
    listEl.appendChild(row);
  });
}

function openTsSftpRenameModal(dir, en, fullPath) {
  openSubModal(
    `重命名 · ${en.name}`,
    `<label>新名称<input id="ts-sm-rename" type="text"></label>`,
    '重命名',
    async () => {
      if (!isCurrentTsDir(dir)) return closeSubModal();
      const nextName = $('ts-sm-rename')?.value;
      if (!nextName || nextName === en.name) return closeSubModal();
      if (nextName === '.' || nextName === '..' || nextName.includes('/') || nextName.includes('\\')) {
        showToast('名称不能包含 / 或 \\');
        return;
      }
      const newPath = joinRemotePath(dir.path, nextName);
      try {
        await invoke('sftp_rename', { hostId: dir.hostId, oldPath: fullPath, newPath });
        closeSubModal();
        showToast('已重命名', 'info');
        if (isCurrentTsDir(dir)) tsSftpLoadDir(dir.path);
      } catch (err) { showToast(`重命名失败: ${err}`); }
    }
  );
  setTimeout(() => {
    const inp = $('ts-sm-rename');
    if (inp) { inp.value = en.name; inp.focus(); inp.select(); }
  }, 40);
}

async function removeTsSftpEntry(dir, en, fullPath, hostLabel) {
  if (!isCurrentTsDir(dir)) return showToast('目录已变化，请刷新后重试');
  if (!await showConfirm({
    title: en.is_dir ? '删除目录' : '删除文件',
    message: `确定从 ${hostLabel} 删除以下路径？\n${JSON.stringify(fullPath)}`,
    confirmText: '删除',
  })) return;
  if (!isCurrentTsDir(dir)) return;
  try {
    await invoke('sftp_remove', { hostId: dir.hostId, path: fullPath, isDir: !!en.is_dir });
    showToast('已删除', 'info');
    if (isCurrentTsDir(dir)) tsSftpLoadDir(dir.path);
  } catch (err) { showToast(`删除失败: ${err}`); }
}

function showTsSftpCtxMenu(e, dir, en, fullPath, hostLabel) {
  let menu = document.getElementById('host-ctx-menu');
  if (!menu) {
    menu = document.createElement('div');
    menu.id = 'host-ctx-menu';
    document.body.appendChild(menu);
  }
  const items = en.is_dir
    ? [
        { label: '打开目录', icon: '📁', action: () => tsSftpLoadDir(fullPath) },
        { label: '在终端中 cd 到此目录', icon: '›_', action: () => { if (activeSessionId) { sendTerminalInput(activeSessionId, `cd ${shQuote(fullPath)}\n`); sessions.get(activeSessionId)?.term.focus(); } } },
        { sep: true },
        { label: '重命名', icon: 'Aa', action: () => openTsSftpRenameModal(dir, en, fullPath) },
        { label: '修改权限 (chmod)', icon: '🔒', action: () => openChmodModal({ hostId: dir.hostId, path: fullPath, name: en.name, perm: en.perm, onDone: () => { if (isCurrentTsDir(dir)) tsSftpLoadDir(dir.path); } }) },
        { label: '删除目录', danger: true, icon: '×', action: () => removeTsSftpEntry(dir, en, fullPath, hostLabel) },
      ]
    : [
        { label: '在线编辑', icon: '✎', action: () => openRemoteEditor({ hostId: dir.hostId, hostLabel, path: fullPath }) },
        { label: '插入路径到终端', icon: '›_', action: () => { if (activeSessionId) { sendTerminalInput(activeSessionId, shQuote(fullPath)); sessions.get(activeSessionId)?.term.focus(); } } },
        { label: '下载到本地', icon: '↓', action: async () => {
          showToast(`正在下载 ${en.name} …`, 'info');
          try {
            const dl = await invoke('sftp_download', { hostId: dir.hostId, remotePath: fullPath, filename: en.name });
            showToast(`已下载：${dl.path} (${formatBytes(dl.bytes)})`, 'info');
          } catch (err) { showToast(`下载失败: ${err}`); }
        } },
        { sep: true },
        { label: '重命名', icon: 'Aa', action: () => openTsSftpRenameModal(dir, en, fullPath) },
        { label: '修改权限 (chmod)', icon: '🔒', action: () => openChmodModal({ hostId: dir.hostId, path: fullPath, name: en.name, perm: en.perm, onDone: () => { if (isCurrentTsDir(dir)) tsSftpLoadDir(dir.path); } }) },
        { label: '删除文件', danger: true, icon: '×', action: () => removeTsSftpEntry(dir, en, fullPath, hostLabel) },
      ];
  menu.innerHTML = '';
  items.forEach(it => {
    if (it.sep) {
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      menu.appendChild(sep);
      return;
    }
    const b = document.createElement('button');
    b.className = 'ctx-item' + (it.danger ? ' danger' : '');
    b.innerHTML = `<span class="ctx-icon">${escapeHtml(it.icon)}</span><span>${escapeHtml(it.label)}</span>`;
    b.addEventListener('click', ev => { ev.stopPropagation(); hideHostCtxMenu(); it.action(); });
    menu.appendChild(b);
  });
  menu.hidden = false;
  const rect = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(e.clientX, window.innerWidth - rect.width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(e.clientY, window.innerHeight - rect.height - 8))}px`;
}

async function tsSftpLoadDir(dirPath, hostOverride = null) {
  const active = hostOverride || getActiveSftpHost();
  if (!active) return;
  const revision = invalidateTsSftp();
  const target = dirPath || '~';
  const hostId = active.id;
  const pathEl = $('ts-sftp-path');
  const statusEl = $('ts-sftp-status');
  const listEl = $('ts-sftp-list');
  if (pathEl) pathEl.value = target;
  if (statusEl) statusEl.textContent = `读取 ${target} …`;
  const pending = () => {
    const cur = getActiveSftpHost();
    return revision === tsSftpRevision && !!cur && cur.id === hostId;
  };
  try {
    const res = await invoke('sftp_list', { hostId, path: target });
    if (!pending()) return;
    const resolved = res.path || target;
    const entries = res.entries || [];
    tsSftpEntries = entries;
    tsSftpDirectory = { hostId, path: resolved, names: new Set(entries.map(e => e.name)) };
    tsSftpHostPaths.set(hostId, resolved);
    if (pathEl) pathEl.value = resolved;
    if (statusEl) statusEl.textContent = `${entries.length} 项 · 双击编辑文件`;
    renderTsSftpEntries();
  } catch (err) {
    if (!pending()) return;
    tsSftpEntries = [];
    if (statusEl) statusEl.textContent = `读取失败: ${String(err).split('\n')[0]}`;
    if (listEl) listEl.innerHTML = `<div class="ts-empty" style="color:#f87171">${escapeHtml(err)}</div>`;
  }
}

async function tsSftpUploadBrowserFiles(fileList, dir = tsSftpDirectory) {
  if (!fileList?.length) return;
  if (!isCurrentTsDir(dir)) return showToast('请先打开目标目录');
  const { hostId, path: remoteDir, names } = dir;
  const hostLabel = getActiveSftpHost()?.label || `Host #${hostId}`;
  for (const file of Array.from(fileList)) {
    if (!isCurrentTsDir(dir)) return;
    if (file.size > 64 * 1024 * 1024) {
      showToast('单文件上传暂限制 64 MiB 以内');
      continue;
    }
    const overwrite = names.has(file.name);
    if (overwrite && !await showConfirm({
      title: '覆盖远程文件',
      message: `${hostLabel}\n${joinRemotePath(remoteDir, file.name)} 已存在，确认替换？`,
      confirmText: '覆盖',
    })) continue;
    if (!isCurrentTsDir(dir)) return;
    showToast(`正在上传 ${file.name} (${formatBytes(file.size)}) …`, 'info');
    const transferId = newSftpTransferId('up', file.name, file.size || 0);
    try {
      const buf = new Uint8Array(await file.arrayBuffer());
      if (!isCurrentTsDir(dir)) {
        updateSftpTransfer(transferId, { state: 'cancelled' });
        return;
      }
      await invoke('sftp_upload', { hostId, remoteDir, filename: file.name, dataB64: toBase64(buf), overwrite, transferId });
      updateSftpTransfer(transferId, { state: 'done', done: file.size || 0, total: file.size || 0 });
      names.add(file.name);
      showToast(`已上传：${file.name}`, 'info');
    } catch (err) {
      updateSftpTransfer(transferId, { state: String(err).includes('取消') ? 'cancelled' : 'error' });
      showToast(`上传 ${file.name} 失败: ${err}`);
    }
  }
  if (isCurrentTsDir(dir)) tsSftpLoadDir(remoteDir);
}

$('ts-sftp-follow')?.addEventListener('click', () => {
  sftpFollowCwd = !sftpFollowCwd;
  saveSetting('sftpFollowCwd', String(sftpFollowCwd));
  $('ts-sftp-follow')?.classList.toggle('active', sftpFollowCwd);
  showToast(sftpFollowCwd ? '已开启跟随终端目录 (OSC 7)' : '已关闭跟随终端目录', 'info');
  if (sftpFollowCwd) syncTermSidebarSftp();
});
$('ts-sftp-home')?.addEventListener('click', () => tsSftpLoadDir('~'));
$('ts-sftp-refresh')?.addEventListener('click', () => tsSftpLoadDir($('ts-sftp-path')?.value || '~'));
$('ts-sftp-up')?.addEventListener('click', () => {
  const cur = ($('ts-sftp-path')?.value || '/').replace(/\/+$/, '');
  const idx = cur.lastIndexOf('/');
  tsSftpLoadDir(idx <= 0 ? '/' : cur.slice(0, idx));
});
$('ts-sftp-path')?.addEventListener('keydown', e => {
  if (e.key === 'Enter') tsSftpLoadDir($('ts-sftp-path').value.trim() || '/');
});
$('ts-sftp-filter')?.addEventListener('input', renderTsSftpEntries);
$('ts-sftp-upload')?.addEventListener('click', () => $('ts-sftp-file-input')?.click());
$('ts-sftp-file-input')?.addEventListener('change', async e => {
  const files = e.target.files;
  e.target.value = '';
  await tsSftpUploadBrowserFiles(files);
});
$('ts-sftp-mkdir')?.addEventListener('click', () => {
  const dir = tsSftpDirectory;
  if (!isCurrentTsDir(dir)) return showToast('请先打开目标目录');
  openSubModal(
    '新建远程文件夹',
    `<label>文件夹名称<input id="ts-sftp-mkdir-name" type="text" placeholder="new-folder"></label>`,
    '创建',
    async () => {
      if (!isCurrentTsDir(dir)) return closeSubModal();
      const name = $('ts-sftp-mkdir-name')?.value.trim();
      if (!name || name.includes('/') || name.includes('\\')) { showToast('请输入合法文件夹名称'); return; }
      try {
        await invoke('sftp_mkdir', { hostId: dir.hostId, path: joinRemotePath(dir.path, name) });
        closeSubModal();
        showToast(`已创建 ${name}`, 'info');
        if (isCurrentTsDir(dir)) tsSftpLoadDir(dir.path);
      } catch (err) { showToast(`创建失败: ${err}`); }
    }
  );
  setTimeout(() => $('ts-sftp-mkdir-name')?.focus(), 40);
});
$('ts-sftp-newfile')?.addEventListener('click', () => {
  const dir = tsSftpDirectory;
  if (!isCurrentTsDir(dir)) return showToast('请先打开目标目录');
  const hostLabel = getActiveSftpHost()?.label || `Host #${dir.hostId}`;
  openSubModal(
    '新建远程文本文件',
    `<label>文件名<input id="ts-sftp-newfile-name" type="text" placeholder="example.conf"></label>`,
    '创建并编辑',
    () => {
      if (!isCurrentTsDir(dir)) return closeSubModal();
      const name = $('ts-sftp-newfile-name')?.value.trim();
      if (!name || name === '.' || name === '..' || name.includes('/') || name.includes('\\')) {
        showToast('请输入合法文件名');
        return;
      }
      if (dir.names.has(name)) {
        showToast('文件已存在，请直接双击编辑');
        return;
      }
      closeSubModal();
      openRemoteEditor({ hostId: dir.hostId, hostLabel, path: joinRemotePath(dir.path, name), isNew: true });
    }
  );
  setTimeout(() => $('ts-sftp-newfile-name')?.focus(), 40);
});
const tsSftpListEl = $('ts-sftp-list');
tsSftpListEl?.addEventListener('dragover', e => {
  if (!isCurrentTsDir(tsSftpDirectory)) return;
  e.preventDefault();
  tsSftpListEl.classList.add('drag-over');
});
tsSftpListEl?.addEventListener('dragleave', e => {
  if (!tsSftpListEl.contains(e.relatedTarget)) tsSftpListEl.classList.remove('drag-over');
});
tsSftpListEl?.addEventListener('drop', async e => {
  e.preventDefault();
  tsSftpListEl.classList.remove('drag-over');
  await tsSftpUploadBrowserFiles(e.dataTransfer?.files);
});

function permStrToOctal(perm) {
  const s = String(perm || '');
  if (s.length < 10) return '644';
  const triad = off => (s[off] === 'r' ? 4 : 0) + (s[off + 1] === 'w' ? 2 : 0) + (s[off + 2] === 'x' || s[off + 2] === 's' || s[off + 2] === 't' ? 1 : 0);
  return `${triad(1)}${triad(4)}${triad(7)}`;
}

function openChmodModal({ hostId, path, name, perm, onDone }) {
  const initial = permStrToOctal(perm);
  const roles = [['所有者', 0], ['用户组', 1], ['其他人', 2]];
  const bits = [['读 (r)', 4], ['写 (w)', 2], ['执行 (x)', 1]];
  const gridHtml =
    '<div class="chmod-grid">' +
    '<div></div>' + bits.map(([lbl]) => `<div class="chmod-hdr">${lbl}</div>`).join('') +
    roles.map(([rl, ri]) =>
      `<div class="chmod-lbl">${rl}</div>` +
      bits.map(([, b]) => `<div class="chmod-cell"><input type="checkbox" class="chmod-bit" data-role="${ri}" data-bit="${b}"></div>`).join('')
    ).join('') +
    '</div>';
  openSubModal(
    `修改权限 · ${name}`,
    `<div style="font-size:11.5px;color:var(--text-muted);margin-bottom:4px" class="mono">${escapeHtml(path)}</div>` +
    gridHtml +
    `<label>八进制权限（000 ~ 777）<input id="chmod-octal-input" class="mono" type="text" maxlength="4" value="${initial}"></label>` +
    `<div class="chmod-presets">` +
    ['644', '755', '600', '700'].map(p => `<button type="button" class="ws-btn chmod-preset" data-mode="${p}">${p}</button>`).join('') +
    `</div>`,
    '应用权限',
    async () => {
      const mode = ($('chmod-octal-input')?.value || '').trim();
      if (!/^[0-7]{3,4}$/.test(mode) || parseInt(mode, 8) > 0o777) {
        showToast('请输入 000 ~ 777 的八进制权限（如 644、755）');
        return;
      }
      try {
        const nextPerm = await invoke('sftp_chmod', { hostId, path, mode });
        closeSubModal();
        showToast(`已修改 ${name} 权限为 ${nextPerm} (${mode})`, 'info');
        if (onDone) onDone(nextPerm);
      } catch (err) {
        showToast(`修改权限失败: ${err}`);
      }
    }
  );
  setTimeout(() => {
    const inp = $('chmod-octal-input');
    const syncBoxes = modeStr => {
      const padded = String(modeStr || '').padStart(3, '0').slice(-3);
      document.querySelectorAll('.chmod-bit').forEach(chk => {
        const r = parseInt(chk.dataset.role, 10);
        const b = parseInt(chk.dataset.bit, 10);
        const d = parseInt(padded[r], 10);
        chk.checked = Number.isFinite(d) && (d & b) !== 0;
      });
    };
    const syncOctal = () => {
      const digits = [0, 0, 0];
      document.querySelectorAll('.chmod-bit').forEach(chk => {
        if (chk.checked) digits[parseInt(chk.dataset.role, 10)] += parseInt(chk.dataset.bit, 10);
      });
      if (inp) inp.value = digits.join('');
    };
    syncBoxes(initial);
    document.querySelectorAll('.chmod-bit').forEach(chk => chk.addEventListener('change', syncOctal));
    inp?.addEventListener('input', () => {
      if (/^[0-7]{3,4}$/.test(inp.value.trim())) syncBoxes(inp.value.trim());
    });
    document.querySelectorAll('.chmod-preset').forEach(btn => {
      btn.addEventListener('click', () => {
        if (inp) inp.value = btn.dataset.mode;
        syncBoxes(btn.dataset.mode);
      });
    });
    inp?.focus();
    inp?.select?.();
  }, 30);
}

/* ---- 远程文本文件编辑器（支持 Ctrl+S 原子保存、Ctrl+F 查找、LF/CRLF 切换、Tab 缩进、未保存提示） ---- */
const editorState = {
  open: false,
  hostId: null,
  hostLabel: '',
  path: '',
  isNew: false,
  originalContent: '',
  dirty: false,
  saving: false,
  loading: false,
  rev: 0,
  wrap: true,
  isCrlf: false,
};

function updateEditorDirtyUI() {
  const dot = $('editor-dirty-dot');
  if (dot) dot.hidden = !editorState.dirty;
  const saveBtn = $('editor-save-btn');
  if (saveBtn) {
    saveBtn.disabled = editorState.loading || editorState.saving || (!editorState.dirty && !editorState.isNew);
    saveBtn.textContent = editorState.saving ? '保存中…' : '保存';
  }
}

function updateEditorCursorInfo() {
  const ta = $('editor-textarea');
  const el = $('editor-cursor-info');
  if (!ta || !el) return;
  const pos = ta.selectionStart || 0;
  const before = (ta.value || '').slice(0, pos);
  const lines = before.split('\n');
  const line = lines.length;
  const col = lines[lines.length - 1].length + 1;
  el.textContent = `行 ${line}, 列 ${col} · UTF-8 · ${editorState.isCrlf ? 'CRLF' : 'LF'}`;
}

function setEditorError(msg) {
  const bar = $('editor-error-bar');
  if (!bar) return;
  if (msg) {
    bar.textContent = String(msg);
    bar.hidden = false;
  } else {
    bar.textContent = '';
    bar.hidden = true;
  }
}

async function openRemoteEditor({ hostId, hostLabel = '', path, isNew = false }) {
  if (editorState.open && editorState.dirty) {
    const ok = await showConfirm({
      title: '放弃未保存的修改',
      message: `「${editorState.path}」有未保存的修改，确定放弃并打开新文件？`,
      confirmText: '放弃并打开',
    });
    if (!ok) return false;
  }
  const overlay = $('editor-modal-overlay');
  const ta = $('editor-textarea');
  if (!overlay || !ta) return false;

  const myRev = ++editorState.rev;
  editorState.open = true;
  editorState.hostId = hostId;
  editorState.hostLabel = hostLabel || `Host #${hostId}`;
  editorState.path = path;
  editorState.isNew = !!isNew;
  editorState.originalContent = '';
  editorState.dirty = false;
  editorState.saving = false;
  editorState.loading = !isNew;
  editorState.isCrlf = false;

  const fileName = String(path || '').split('/').pop() || path;
  if ($('editor-file-name')) $('editor-file-name').textContent = fileName;
  if ($('editor-host-pill')) $('editor-host-pill').textContent = editorState.hostLabel;
  if ($('editor-meta-pill')) $('editor-meta-pill').textContent = isNew ? '新建文件' : '加载中…';
  if ($('editor-path-bar')) $('editor-path-bar').textContent = path;
  if ($('editor-status-text')) $('editor-status-text').textContent = isNew ? '新建文件（Ctrl+S 保存到服务器）' : '正在通过 SFTP 读取文件…';
  if ($('editor-eol-btn')) $('editor-eol-btn').textContent = 'LF';
  closeEditorFindBar();
  setEditorError('');
  ta.value = '';
  ta.disabled = !isNew;
  overlay.hidden = false;
  updateEditorDirtyUI();

  if (isNew) {
    updateEditorCursorInfo();
    setTimeout(() => ta.focus(), 30);
    return true;
  }

  try {
    const res = await invoke('sftp_read_text', { hostId, path });
    if (myRev !== editorState.rev || !editorState.open) return false;
    editorState.loading = false;
    editorState.originalContent = res.content || '';
    editorState.dirty = false;
    editorState.isCrlf = !!res.is_crlf;
    if ($('editor-eol-btn')) $('editor-eol-btn').textContent = editorState.isCrlf ? 'CRLF' : 'LF';
    ta.value = editorState.originalContent;
    ta.disabled = false;
    if ($('editor-meta-pill')) {
      $('editor-meta-pill').textContent = `${res.perm || ''} · ${formatBytes(res.size || 0)}`.trim().replace(/^·\s*/, '');
    }
    if ($('editor-status-text')) $('editor-status-text').textContent = '已加载（Ctrl+S 原子保存，保留原文件权限）';
    updateEditorDirtyUI();
    updateEditorCursorInfo();
    setTimeout(() => ta.focus(), 30);
    return true;
  } catch (err) {
    if (myRev !== editorState.rev || !editorState.open) return false;
    editorState.loading = false;
    ta.disabled = true;
    setEditorError(err);
    if ($('editor-meta-pill')) $('editor-meta-pill').textContent = '读取失败';
    if ($('editor-status-text')) $('editor-status-text').textContent = '无法在线编辑';
    updateEditorDirtyUI();
    return false;
  }
}

function refreshMatchingSftpViews(hostId, remotePath) {
  const idx = String(remotePath || '').lastIndexOf('/');
  const parent = idx <= 0 ? '/' : remotePath.slice(0, idx);
  if (tsSftpDirectory && tsSftpDirectory.hostId === hostId && tsSftpDirectory.path === parent) {
    tsSftpLoadDir(parent);
  }
  if (sftpDirectory && sftpDirectory.hostId === hostId && sftpDirectory.path === parent && $('sftp-view')?.classList.contains('active')) {
    sftpLoadDir(parent);
  }
}

async function saveRemoteEditor() {
  if (!editorState.open || editorState.loading || editorState.saving) return false;
  const ta = $('editor-textarea');
  if (!ta || ta.disabled) return false;
  const content = ta.value;
  const myRev = editorState.rev;
  editorState.saving = true;
  setEditorError('');
  if ($('editor-status-text')) $('editor-status-text').textContent = '正在原子保存到服务器…';
  updateEditorDirtyUI();
  try {
    await invoke('sftp_save_text', {
      hostId: editorState.hostId,
      remotePath: editorState.path,
      content,
      overwrite: !editorState.isNew,
    });
    if (myRev !== editorState.rev) return true;
    editorState.isNew = false;
    editorState.originalContent = content;
    editorState.dirty = false;
    editorState.saving = false;
    const now = new Date();
    const p = n => String(n).padStart(2, '0');
    const stamp = `${p(now.getHours())}:${p(now.getMinutes())}:${p(now.getSeconds())}`;
    if ($('editor-meta-pill')) $('editor-meta-pill').textContent = `${formatBytes(new TextEncoder().encode(content).length)}`;
    if ($('editor-status-text')) $('editor-status-text').textContent = `已保存 ${stamp}`;
    showToast(`已保存 ${editorState.path}`, 'info');
    updateEditorDirtyUI();
    refreshMatchingSftpViews(editorState.hostId, editorState.path);
    return true;
  } catch (err) {
    if (myRev !== editorState.rev) return false;
    editorState.saving = false;
    setEditorError(`保存失败：${err}`);
    if ($('editor-status-text')) $('editor-status-text').textContent = '保存失败（本地编辑内容已保留）';
    updateEditorDirtyUI();
    showToast(`保存失败：${err}`);
    return false;
  }
}

async function closeRemoteEditor(force = false) {
  if (!editorState.open) return true;
  if (!force && editorState.dirty) {
    const ok = await showConfirm({
      title: '未保存的修改',
      message: `「${editorState.path}」有未保存的修改，确定放弃并关闭？`,
      confirmText: '放弃并关闭',
    });
    if (!ok) return false;
  }
  editorState.rev += 1;
  editorState.open = false;
  editorState.dirty = false;
  editorState.saving = false;
  editorState.loading = false;
  const overlay = $('editor-modal-overlay');
  if (overlay) overlay.hidden = true;
  return true;
}

$('editor-textarea')?.addEventListener('input', () => {
  if (!editorState.open || editorState.loading) return;
  const ta = $('editor-textarea');
  editorState.dirty = editorState.isNew ? true : ta.value !== editorState.originalContent;
  updateEditorDirtyUI();
  updateEditorCursorInfo();
});
$('editor-textarea')?.addEventListener('click', updateEditorCursorInfo);
$('editor-textarea')?.addEventListener('keyup', updateEditorCursorInfo);
let editorFindMatches = [];
let editorFindIdx = -1;
let editorFindCase = false;

function findTextOffsets(haystack, needle, caseSensitive) {
  if (!haystack || !needle) return [];
  const hay = caseSensitive ? haystack : haystack.toLowerCase();
  const q = caseSensitive ? needle : needle.toLowerCase();
  const hits = [];
  let pos = 0;
  while (pos <= hay.length - q.length) {
    const idx = hay.indexOf(q, pos);
    if (idx === -1) break;
    hits.push({ start: idx, end: idx + needle.length });
    pos = idx + Math.max(1, q.length);
    if (hits.length >= 2000) break;
  }
  return hits;
}

function openEditorFindBar() {
  const bar = $('editor-find-bar');
  const inp = $('editor-find-input');
  if (!bar) return;
  bar.hidden = false;
  if (inp) {
    inp.focus();
    inp.select();
    runEditorFind(0);
  }
}

function closeEditorFindBar() {
  const bar = $('editor-find-bar');
  if (bar) bar.hidden = true;
  editorFindMatches = [];
  editorFindIdx = -1;
  if ($('editor-find-count')) $('editor-find-count').textContent = '0/0';
}

function jumpEditorFind(delta) {
  const ta = $('editor-textarea');
  const cnt = $('editor-find-count');
  if (!ta || !editorFindMatches.length) {
    if (cnt) cnt.textContent = '0/0';
    return;
  }
  editorFindIdx = (editorFindIdx + delta + editorFindMatches.length) % editorFindMatches.length;
  const m = editorFindMatches[editorFindIdx];
  ta.focus();
  ta.setSelectionRange?.(m.start, m.end);
  if (cnt) cnt.textContent = `${editorFindIdx + 1}/${editorFindMatches.length}`;
  updateEditorCursorInfo();
}

function runEditorFind(delta = 0) {
  const ta = $('editor-textarea');
  const q = $('editor-find-input')?.value || '';
  if (!ta || !q) {
    editorFindMatches = [];
    editorFindIdx = -1;
    if ($('editor-find-count')) $('editor-find-count').textContent = '0/0';
    return;
  }
  editorFindMatches = findTextOffsets(ta.value || '', q, editorFindCase);
  if (!editorFindMatches.length) {
    editorFindIdx = -1;
    if ($('editor-find-count')) $('editor-find-count').textContent = '0/0';
    return;
  }
  editorFindIdx = delta === 0 ? -1 : editorFindIdx;
  jumpEditorFind(delta === 0 ? 1 : delta);
}

$('editor-textarea')?.addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key || '').toLowerCase() === 's') {
    e.preventDefault();
    e.stopPropagation();
    saveRemoteEditor();
  } else if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key || '').toLowerCase() === 'f') {
    e.preventDefault();
    e.stopPropagation();
    openEditorFindBar();
  } else if (e.key === 'Tab' && !e.ctrlKey && !e.metaKey) {
    e.preventDefault();
    const ta = e.currentTarget;
    const start = ta.selectionStart;
    const end = ta.selectionEnd;
    ta.value = ta.value.slice(0, start) + '  ' + ta.value.slice(end);
    ta.selectionStart = ta.selectionEnd = start + 2;
    editorState.dirty = editorState.isNew ? true : ta.value !== editorState.originalContent;
    updateEditorDirtyUI();
    updateEditorCursorInfo();
  }
});
$('editor-find-btn')?.addEventListener('click', openEditorFindBar);
$('editor-find-close')?.addEventListener('click', () => { closeEditorFindBar(); $('editor-textarea')?.focus(); });
$('editor-find-prev')?.addEventListener('click', () => jumpEditorFind(-1));
$('editor-find-next')?.addEventListener('click', () => jumpEditorFind(1));
$('editor-find-case')?.addEventListener('click', () => {
  editorFindCase = !editorFindCase;
  $('editor-find-case')?.classList.toggle('active', editorFindCase);
  runEditorFind(0);
});
$('editor-find-input')?.addEventListener('input', () => runEditorFind(0));
$('editor-find-input')?.addEventListener('keydown', e => {
  if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); jumpEditorFind(e.shiftKey ? -1 : 1); }
  else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeEditorFindBar(); $('editor-textarea')?.focus(); }
});
$('editor-eol-btn')?.addEventListener('click', () => {
  const ta = $('editor-textarea');
  if (!ta || ta.disabled) return;
  editorState.isCrlf = !editorState.isCrlf;
  const lf = ta.value.replace(/\r\n/g, '\n');
  ta.value = editorState.isCrlf ? lf.replace(/\n/g, '\r\n') : lf;
  if ($('editor-eol-btn')) $('editor-eol-btn').textContent = editorState.isCrlf ? 'CRLF' : 'LF';
  editorState.dirty = editorState.isNew ? true : ta.value !== editorState.originalContent;
  updateEditorDirtyUI();
  updateEditorCursorInfo();
});
$('editor-save-btn')?.addEventListener('click', () => saveRemoteEditor());
$('editor-close-btn')?.addEventListener('click', () => closeRemoteEditor());
$('editor-reload-btn')?.addEventListener('click', () => {
  if (!editorState.open || editorState.isNew) return;
  openRemoteEditor({ hostId: editorState.hostId, hostLabel: editorState.hostLabel, path: editorState.path, isNew: false });
});
$('editor-wrap-btn')?.addEventListener('click', () => {
  editorState.wrap = !editorState.wrap;
  $('editor-wrap-btn')?.classList.toggle('active', editorState.wrap);
  $('editor-textarea')?.classList.toggle('no-wrap', !editorState.wrap);
});
$('editor-modal-overlay')?.addEventListener('mousedown', e => {
  if (e.target === $('editor-modal-overlay')) closeRemoteEditor();
});
$('ts-open-font')?.addEventListener('click', () => {
  tsFontSubOpen = true;
  syncTermSidebarState();
});
$('ts-back-themes')?.addEventListener('click', () => {
  tsFontSubOpen = false;
  syncTermSidebarState();
});
$('ts-font-family')?.addEventListener('change', e => {
  appSettings.fontFamily = e.target.value;
  saveSetting('fontFamily', appSettings.fontFamily);
  applyAppearance();
});
$('ts-font-size')?.addEventListener('input', e => {
  appSettings.fontSize = parseInt(e.target.value, 10) || 14;
  saveSetting('fontSize', String(appSettings.fontSize));
  applyAppearance();
});
$('ts-font-dec')?.addEventListener('click', () => adjustFontSize(-1));
$('ts-font-inc')?.addEventListener('click', () => adjustFontSize(1));
$('ts-term-fg')?.addEventListener('input', e => {
  appSettings.termFg = e.target.value;
  saveSetting('termFg', appSettings.termFg);
  applyAppearance();
});
$('ts-reset-fg')?.addEventListener('click', () => {
  appSettings.termFg = '';
  saveSetting('termFg', '');
  applyAppearance();
  showToast('终端文字颜色已恢复跟随主题', 'info');
});
$('ts-cursor-style')?.addEventListener('change', e => {
  appSettings.cursorStyle = e.target.value;
  saveSetting('cursorStyle', appSettings.cursorStyle);
  applyAppearance();
});
$('ts-cursor-blink')?.addEventListener('change', e => {
  appSettings.cursorBlink = e.target.checked;
  saveSetting('cursorBlink', String(appSettings.cursorBlink));
  applyAppearance();
});
$('ts-snippet-search')?.addEventListener('input', renderTermSidebarSnippets);
$('ts-snippet-add')?.addEventListener('click', () => {
  $('qc-add-btn')?.click();
});
$('ts-history-refresh')?.addEventListener('click', renderTermSidebarHistory);

/* ================= 热门增强：广播输入 / 断线重连 / 查找 / 导出 / 清屏 / 导入 SSH Config ================= */
let broadcastEnabled = false;

function getBroadcastTargets(sourceId) {
  const source = sessions.get(sourceId);
  if (!source || source.disconnected || source.manualClose) return [];
  if (!broadcastEnabled) return [sourceId];
  const pool = paneIds.length > 1 ? paneIds : [...sessions.keys()];
  const live = pool.filter(sid => {
    const sv = sessions.get(sid);
    return sv && !sv.disconnected && !sv.manualClose;
  });
  return live.length ? live : [sourceId];
}

function sendTerminalInput(sourceId, text) {
  if (!text) return;
  const payload = toBase64(new TextEncoder().encode(text));
  const targets = getBroadcastTargets(sourceId);
  targets.forEach(sid => {
    const sv = sessions.get(sid);
    if (sv && !sv.disconnected) {
      invoke('ssh_write', { id: sid, data: payload }).catch(() => {});
    }
  });
}

function syncBroadcastUI() {
  const btn = $('btn-term-broadcast');
  if (!btn) return;
  btn.classList.toggle('active', broadcastEnabled);
  if (broadcastEnabled) {
    const cnt = getBroadcastTargets(activeSessionId).length;
    btn.textContent = `广播(${cnt})`;
    setStatus(`⚠ 广播输入已开启：输入将同步发送到 ${cnt} 个终端`);
  } else {
    btn.textContent = '广播';
    const cur = activeSessionId ? sessions.get(activeSessionId) : null;
    if (cur) setStatus(cur.disconnected ? `${cur.name} 已断开` : `已连接 ${cur.name}`);
  }
}

async function pasteTextToTerminal(sourceId, text) {
  if (!text) return false;
  const normalized = String(text);
  const nonEmptyLines = normalized.split(/\r?\n/).filter(l => l.trim().length > 0);
  if (/\r?\n/.test(normalized) && nonEmptyLines.length >= 2) {
    const preview = normalized.split(/\r?\n/).slice(0, 6).join('\n');
    const suffix = normalized.split(/\r?\n/).length > 6 ? '\n…' : '';
    const ok = await showConfirm({
      title: `粘贴多行文本（共 ${nonEmptyLines.length} 行）`,
      message: `以下内容可能包含多条命令并立即执行，确认粘贴？\n\n${preview}${suffix}`,
      confirmText: '确认粘贴',
      danger: true,
    });
    if (!ok || sourceId !== activeSessionId) return false;
  }
  sendTerminalInput(sourceId, normalized);
  return true;
}

$('btn-term-broadcast')?.addEventListener('click', async () => {
  if (!broadcastEnabled && paneIds.length <= 1) {
    const liveOthers = [...sessions.entries()].filter(([sid, sv]) => sid !== activeSessionId && !sv.disconnected && !sv.manualClose);
    if (liveOthers.length > 0) {
      const ok = await showConfirm({
        title: '开启全局广播输入',
        message: `当前未处于分屏模式，开启广播后输入和粘贴将同步发送到全部 ${liveOthers.length + 1} 个在线会话（包括后台标签）。确定开启？`,
        confirmText: '开启广播',
        danger: true,
      });
      if (!ok) return;
    }
  }
  broadcastEnabled = !broadcastEnabled;
  syncBroadcastUI();
  showToast(
    broadcastEnabled
      ? (paneIds.length > 1 ? '已开启当前工作区广播输入（再次点击关闭）' : '已开启全局广播输入（再次点击关闭）')
      : '已关闭广播输入',
    'info'
  );
});

/* ================= 本地命令历史搜索 / 补全 & 批量执行面板 ================= */
let cmdHistory = []; // [{ cmd, ts, count, fav, host }] max 500
let chOpen = false;
let chItems = [];
let chSelectedIdx = 0;
let chSnippetsCache = [];

const CMD_SECRET_RE = /(password|passwd|passphrase|secret|token|api[_-]?key|access[_-]?key|authorization)\s*[:=]|--password\s+\S+|\bmysql\b.*\s-p\S+/i;
const PROMPT_SECRET_RE = /(password|passphrase|enter pin|verification code|\botp\b|sudo.*password)\s*:?\s*$/i;

function getLastTerminalLine(term) {
  try {
    const buf = term?.buffer?.active;
    if (!buf) return '';
    const line = buf.getLine(buf.baseY + buf.cursorY);
    return line ? line.translateToString(true) : '';
  } catch (e) {
    return '';
  }
}

function shouldRecordCommand(cmd, lastLine = '') {
  const s = String(cmd || '');
  if (!s.trim() || s.trim().length < 2) return false;
  if (s.startsWith(' ')) return false; // 尊重 shell ignorespace 习惯
  if (s.length > 400 || /[\r\n]/.test(s)) return false;
  if (CMD_SECRET_RE.test(s)) return false;
  if (lastLine && PROMPT_SECRET_RE.test(lastLine)) return false;
  return true;
}

function recordExecutedCommand(rawCmd, hostLabel = '', lastLine = '') {
  if (!shouldRecordCommand(rawCmd, lastLine)) return false;
  const cmd = String(rawCmd).trim();
  const now = Math.floor(Date.now() / 1000);
  const existingIdx = cmdHistory.findIndex(it => it.cmd === cmd);
  if (existingIdx !== -1) {
    const [existing] = cmdHistory.splice(existingIdx, 1);
    existing.ts = now;
    existing.count = (existing.count || 1) + 1;
    if (hostLabel) existing.host = hostLabel;
    cmdHistory.unshift(existing);
  } else {
    cmdHistory.unshift({ cmd, ts: now, count: 1, fav: false, host: hostLabel || '' });
  }
  cmdHistory.sort((a, b) => (Number(!!b.fav) - Number(!!a.fav)) || ((b.ts || 0) - (a.ts || 0)));
  if (cmdHistory.length > 500) {
    const favs = cmdHistory.filter(it => it.fav);
    const nonFavs = cmdHistory.filter(it => !it.fav).slice(0, Math.max(0, 500 - favs.length));
    cmdHistory = [...favs, ...nonFavs];
  }
  saveSetting('cmdHistory', cmdHistory);
  return true;
}

function trackTerminalCommandInput(id, data) {
  const s = sessions.get(id);
  if (!s || !data || s.disconnected) return;
  if (s.term?.buffer?.active?.type === 'alternate') { s._cmdBuf = ''; return; }
  const str = String(data);
  if (str.includes('\x03') || str.includes('\x15')) { s._cmdBuf = ''; return; }
  if (str.startsWith('\x1b')) { s._cmdBuf = ''; return; }
  if (typeof s._cmdBuf !== 'string') s._cmdBuf = '';
  for (const ch of str) {
    if (ch === '\r' || ch === '\n') {
      const lastLine = getLastTerminalLine(s.term);
      recordExecutedCommand(s._cmdBuf, s.name, lastLine);
      s._cmdBuf = '';
    } else if (ch === '\x7f' || ch === '\b') {
      s._cmdBuf = s._cmdBuf.slice(0, -1);
    } else if (ch >= ' ') {
      if (s._cmdBuf.length < 420) s._cmdBuf += ch;
    }
  }
}

function buildCmdHistoryItems(query = '') {
  const q = String(query || '').trim().toLowerCase();
  const seen = new Set();
  const list = [];
  for (const it of cmdHistory) {
    if (q && !it.cmd.toLowerCase().includes(q) && !(it.host || '').toLowerCase().includes(q)) continue;
    seen.add(it.cmd);
    list.push({ kind: 'history', cmd: it.cmd, fav: !!it.fav, ts: it.ts || 0, count: it.count || 1, host: it.host || '', label: '' });
  }
  for (const sn of chSnippetsCache) {
    const cmd = String(sn.command || '').trim();
    if (!cmd || seen.has(cmd)) continue;
    if (q && !cmd.toLowerCase().includes(q) && !String(sn.label || '').toLowerCase().includes(q)) continue;
    seen.add(cmd);
    list.push({ kind: 'snippet', cmd, fav: false, ts: 0, count: 0, host: sn.group_name || '', label: sn.label || '' });
  }
  return list.slice(0, 80);
}

function renderCmdHistoryList() {
  const listEl = $('ch-list');
  const metaEl = $('ch-meta');
  if (!listEl) return;
  const q = $('ch-search')?.value || '';
  chItems = buildCmdHistoryItems(q);
  if (chSelectedIdx >= chItems.length) chSelectedIdx = Math.max(0, chItems.length - 1);
  if (metaEl) metaEl.textContent = `${chItems.length} 条记录`;
  listEl.innerHTML = '';
  if (!chItems.length) {
    listEl.innerHTML = '<div class="ts-empty">暂无匹配的命令历史或 Snippet</div>';
    return;
  }
  chItems.forEach((it, idx) => {
    const row = document.createElement('div');
    row.className = 'ch-row' + (idx === chSelectedIdx ? ' selected' : '');
    const metaText = it.kind === 'snippet'
      ? `Snippet · ${it.label}`
      : [it.host, it.ts ? timeAgo(it.ts) : ''].filter(Boolean).join(' · ');
    row.innerHTML =
      `<span class="ch-cmd mono">${escapeHtml(it.cmd)}</span>` +
      `<span class="ch-meta">${escapeHtml(metaText)}</span>` +
      `<span class="ch-acts">` +
      (it.kind === 'history'
        ? `<button type="button" class="ch-act act-fav${it.fav ? ' fav' : ''}" title="${it.fav ? '取消收藏' : '收藏常用命令'}">★</button>` +
          `<button type="button" class="ch-act act-snip" title="存为 Snippet">+</button>` +
          `<button type="button" class="ch-act danger act-del" title="删除记录">×</button>`
        : '') +
      `</span>`;
    row.addEventListener('click', e => {
      if (e.target.closest?.('button')) return;
      applyCmdHistoryItem(it, e.shiftKey);
    });
    row.querySelector('.act-fav')?.addEventListener('click', e => {
      e.stopPropagation();
      const target = cmdHistory.find(x => x.cmd === it.cmd);
      if (!target) return;
      target.fav = !target.fav;
      cmdHistory.sort((a, b) => (Number(!!b.fav) - Number(!!a.fav)) || ((b.ts || 0) - (a.ts || 0)));
      saveSetting('cmdHistory', cmdHistory);
      renderCmdHistoryList();
    });
    row.querySelector('.act-snip')?.addEventListener('click', async e => {
      e.stopPropagation();
      try {
        await invoke('snippet_save', { input: { id: null, label: it.cmd.slice(0, 28), group_name: '默认', command: it.cmd } });
        chSnippetsCache = await invoke('snippet_list').catch(() => chSnippetsCache);
        showToast('已保存为 Snippet', 'info');
      } catch (err) { showToast(`保存失败: ${err}`); }
    });
    row.querySelector('.act-del')?.addEventListener('click', e => {
      e.stopPropagation();
      cmdHistory = cmdHistory.filter(x => x.cmd !== it.cmd);
      saveSetting('cmdHistory', cmdHistory);
      renderCmdHistoryList();
    });
    listEl.appendChild(row);
  });
}

function applyCmdHistoryItem(item, exec = false) {
  if (!item || !activeSessionId) return;
  const sid = activeSessionId;
  closeCmdHistoryPopup();
  if (item.kind === 'snippet' && extractSnippetVars(item.cmd).length > 0) {
    runSnippetWithVars(item.cmd, { exec, title: item.label || '' });
    return;
  }
  sendTerminalInput(sid, exec ? item.cmd + '\n' : item.cmd);
  sessions.get(sid)?.term.focus();
}

async function openCmdHistoryPopup() {
  const popup = $('cmd-history-popup');
  if (!popup) return;
  chOpen = true;
  chSelectedIdx = 0;
  popup.hidden = false;
  $('btn-term-history')?.classList.add('active');
  try { chSnippetsCache = await invoke('snippet_list'); } catch (e) { chSnippetsCache = []; }
  const inp = $('ch-search');
  if (inp) {
    inp.value = '';
    renderCmdHistoryList();
    setTimeout(() => inp.focus(), 20);
  } else {
    renderCmdHistoryList();
  }
}

function closeCmdHistoryPopup() {
  const popup = $('cmd-history-popup');
  chOpen = false;
  if (popup) popup.hidden = true;
  $('btn-term-history')?.classList.remove('active');
  if (activeSessionId) sessions.get(activeSessionId)?.term.focus();
}

$('btn-term-history')?.addEventListener('click', () => chOpen ? closeCmdHistoryPopup() : openCmdHistoryPopup());
$('ch-close-btn')?.addEventListener('click', closeCmdHistoryPopup);
$('ch-search')?.addEventListener('input', () => { chSelectedIdx = 0; renderCmdHistoryList(); });
$('ch-search')?.addEventListener('keydown', e => {
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    if (chItems.length) { chSelectedIdx = (chSelectedIdx + 1) % chItems.length; renderCmdHistoryList(); }
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    if (chItems.length) { chSelectedIdx = (chSelectedIdx - 1 + chItems.length) % chItems.length; renderCmdHistoryList(); }
  } else if (e.key === 'Enter') {
    e.preventDefault();
    if (chItems[chSelectedIdx]) applyCmdHistoryItem(chItems[chSelectedIdx], e.shiftKey);
  } else if (e.key === 'Escape') {
    e.preventDefault();
    closeCmdHistoryPopup();
  }
});

/* ---- 批量执行面板（Compose Pane） ---- */
let batchOpen = false;
const batchSelectedIds = new Set();

function getLiveBatchSessions() {
  return [...sessions.entries()].filter(([, sv]) => sv && !sv.disconnected && !sv.manualClose);
}

function renderBatchBar() {
  const bar = $('batch-exec-bar');
  if (!bar) return;
  bar.hidden = !batchOpen;
  $('btn-term-batch')?.classList.toggle('active', batchOpen);
  if (!batchOpen) return;

  const live = getLiveBatchSessions();
  const liveSet = new Set(live.map(([sid]) => sid));
  for (const sid of [...batchSelectedIds]) {
    if (!liveSet.has(sid)) batchSelectedIds.delete(sid);
  }

  const wrap = $('batch-targets');
  if (wrap) {
    wrap.innerHTML = '';
    if (!live.length) {
      wrap.innerHTML = '<span style="font-size:11px;color:var(--text-muted)">暂无在线会话</span>';
    } else {
      live.forEach(([sid, sv]) => {
        const label = document.createElement('label');
        label.className = 'batch-chip';
        const chk = document.createElement('input');
        chk.type = 'checkbox';
        chk.checked = batchSelectedIds.has(sid);
        chk.addEventListener('change', () => {
          if (chk.checked) batchSelectedIds.add(sid);
          else batchSelectedIds.delete(sid);
          updateBatchCountPill();
        });
        const txt = document.createElement('span');
        txt.textContent = sv.name;
        label.appendChild(chk);
        label.appendChild(txt);
        wrap.appendChild(label);
      });
    }
  }
  updateBatchCountPill();
}

function updateBatchCountPill() {
  const pill = $('batch-count-pill');
  if (!pill) return;
  const n = batchSelectedIds.size;
  pill.textContent = `${n} 台`;
  pill.className = 'pill ' + (n >= 2 ? 'warn' : 'info');
}

function toggleBatchBar(force) {
  batchOpen = typeof force === 'boolean' ? force : !batchOpen;
  if (batchOpen && batchSelectedIds.size === 0) {
    const defaults = paneIds.length > 1 ? paneIds : (activeSessionId ? [activeSessionId] : []);
    defaults.forEach(sid => {
      const sv = sessions.get(sid);
      if (sv && !sv.disconnected && !sv.manualClose) batchSelectedIds.add(sid);
    });
  }
  renderBatchBar();
  requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
  if (batchOpen) setTimeout(() => $('batch-cmd-input')?.focus(), 20);
}

async function executeBatchCommand(runNow = false) {
  const raw = $('batch-cmd-input')?.value || '';
  if (!raw) { showToast('请输入要发送的命令', 'info'); return 0; }
  const targets = [...batchSelectedIds].filter(sid => {
    const sv = sessions.get(sid);
    return sv && !sv.disconnected && !sv.manualClose;
  });
  if (!targets.length) { showToast('请先勾选至少一个在线目标会话', 'info'); return 0; }

  const isMultiLine = /\r?\n/.test(raw) && raw.split(/\r?\n/).filter(l => l.trim()).length >= 2;
  if (runNow && targets.length >= 2 && isMultiLine) {
    const ok = await showConfirm({
      title: `向 ${targets.length} 台主机执行多行脚本`,
      message: `将把多行命令同时发送到 ${targets.map(id => sessions.get(id)?.name || id).join('、')} 并回车执行，确认继续？`,
      confirmText: '确认执行',
      danger: true,
    });
    if (!ok) return 0;
  }

  const text = runNow ? (raw.endsWith('\n') ? raw : raw + '\n') : raw;
  const payload = toBase64(new TextEncoder().encode(text));
  targets.forEach(sid => {
    invoke('ssh_write', { id: sid, data: payload }).catch(() => {});
  });
  if (runNow) recordExecutedCommand(raw.trim(), `${targets.length} 台主机`, '');
  showToast(`已${runNow ? '发送并执行' : '发送'}到 ${targets.length} 台主机`, 'info');
  return targets.length;
}

/* ---- 侧边栏自由拖拽调宽 + 记忆宽度 ---- */
(function initSidebarResizer() {
  const handle = $('ts-resizer');
  const sidebar = $('term-sidebar');
  if (!handle || !sidebar) return;
  handle.addEventListener('dblclick', e => {
    e.preventDefault();
    sidebarWidth = null;
    saveSetting('sidebarWidth', '');
    syncTermSidebarState();
    requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
  });
  handle.addEventListener('pointerdown', e => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const startW = sidebar.getBoundingClientRect().width || 300;
    const pointerId = e.pointerId;
    handle.classList.add('dragging');
    try { if (pointerId != null) handle.setPointerCapture?.(pointerId); } catch (_) {}
    let raf = false;
    const onMove = mv => {
      if (pointerId != null && mv.pointerId != null && mv.pointerId !== pointerId) return;
      sidebarWidth = Math.max(220, Math.min(560, Math.round(startW + (startX - mv.clientX))));
      sidebar.style.width = `${sidebarWidth}px`;
      if (!raf) {
        raf = true;
        requestAnimationFrame(() => { raf = false; paneIds.forEach(pid => sessions.get(pid)?.fit.fit()); });
      }
    };
    const onEnd = mv => {
      if (pointerId != null && mv?.pointerId != null && mv.pointerId !== pointerId) return;
      document.removeEventListener('pointermove', onMove, true);
      document.removeEventListener('pointerup', onEnd, true);
      document.removeEventListener('pointercancel', onEnd, true);
      handle.classList.remove('dragging');
      if (sidebarWidth) saveSetting('sidebarWidth', String(sidebarWidth));
      requestAnimationFrame(() => paneIds.forEach(pid => sessions.get(pid)?.fit.fit()));
    };
    document.addEventListener('pointermove', onMove, true);
    document.addEventListener('pointerup', onEnd, true);
    document.addEventListener('pointercancel', onEnd, true);
  });
})();

/* ================= 全局快速跳转命令面板（Ctrl+Shift+P / 非终端 Ctrl+K） ================= */
let paletteOpen = false;
let paletteItems = [];
let paletteSelectedIdx = 0;
let paletteSnippetsCache = [];

function buildPaletteItems(query = '') {
  const q = String(query || '').trim().toLowerCase();
  const list = [];
  const push = item => {
    const hay = `${item.kindLabel} ${item.title} ${item.sub || ''}`.toLowerCase();
    if (!q || hay.includes(q)) list.push(item);
  };

  // 打开的工作区
  workspaces.forEach(w => {
    push({
      kindLabel: '工作区',
      title: w.name,
      sub: `${w.paneIds.length} 窗格`,
      action: () => activateWorkspace(w.id),
    });
  });

  // 打开的会话
  sessions.forEach((sv, sid) => {
    push({
      kindLabel: '会话',
      title: sv.name,
      sub: sv.disconnected ? '已断开' : '在线',
      action: () => activateSession(sid),
    });
  });

  // 工作区模板
  savedWorkspaceTemplates.forEach(tpl => {
    push({
      kindLabel: '模板',
      title: tpl.name,
      sub: `${tpl.panes.length} 窗格`,
      action: () => launchWorkspaceTemplate(tpl),
    });
  });

  // 已保存主机
  allHosts.forEach(h => {
    const hm = getHostMeta(h.id);
    const addr = `${h.username}@${h.hostname}:${h.port || 22}`;
    push({
      kindLabel: hm.starred ? '★ 主机' : '主机',
      title: h.label || `${h.username}@${h.hostname}`,
      sub: hm.tag ? `[${hm.tag}] ${addr}` : addr,
      action: () => connectSavedHost(h),
    });
  });

  // Snippets
  paletteSnippetsCache.forEach(sn => {
    push({
      kindLabel: 'Snippet',
      title: sn.label,
      sub: sn.command,
      action: () => {
        if (!activeSessionId) return showToast('请先打开一个终端会话', 'info');
        switchView('term');
        runSnippetWithVars(sn.command, { exec: false, title: sn.label });
      },
    });
  });

  // 快捷动作
  const actions = [
    { title: '新建主机 / 快速连接', sub: 'Ctrl+Shift+N', action: () => openModalForNew() },
    { title: '打开本地终端', sub: localShellLabel(appSettings.localShell || runtimePlatform.default_shell), action: () => $('btn-local-cmd')?.click() },
    { title: '切换侧边 SFTP 文件管理器', sub: 'Terminal Files', action: () => { switchView('term'); toggleTermSidebar('sftp'); } },
    { title: '打开命令历史搜索', sub: 'Ctrl+Shift+R', action: () => { if (activeSessionId) { switchView('term'); openCmdHistoryPopup(); } else showToast('请先打开一个终端会话', 'info'); } },
    { title: '打开批量执行面板', sub: 'Compose Pane', action: () => { switchView('term'); toggleBatchBar(true); } },
    { title: '打开服务器运维面板', sub: '进程 / 端口 / Docker / 服务', action: () => openOpsPanel() },
    { title: '切换到 SFTP 页面', sub: 'Full SFTP', action: () => switchView('sftp') },
    { title: '切换到端口转发', sub: 'Port Forwarding', action: () => switchView('forwarding') },
    { title: '打开设置', sub: 'Settings', action: () => switchView('settings') },
    { title: '切换语言（中文 / English）', sub: appSettings.lang === 'zh-CN' ? '→ English' : '→ 简体中文', action: () => {
      appSettings.lang = appSettings.lang === 'zh-CN' ? 'en-US' : 'zh-CN';
      window.currentLang = appSettings.lang;
      saveSetting('lang', appSettings.lang);
      window.applyI18n?.();
    } },
  ];
  actions.forEach(a => push({ kindLabel: '操作', ...a }));

  return list.slice(0, 60);
}

function renderPaletteList() {
  const listEl = $('palette-list');
  const countEl = $('palette-count');
  if (!listEl) return;
  paletteItems = buildPaletteItems($('palette-input')?.value || '');
  if (paletteSelectedIdx >= paletteItems.length) paletteSelectedIdx = Math.max(0, paletteItems.length - 1);
  if (countEl) countEl.textContent = `${paletteItems.length} 项`;
  listEl.innerHTML = '';
  if (!paletteItems.length) {
    listEl.innerHTML = '<div class="ts-empty">没有匹配项</div>';
    return;
  }
  paletteItems.forEach((it, idx) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'palette-row' + (idx === paletteSelectedIdx ? ' selected' : '');
    btn.innerHTML =
      `<span class="palette-kind">${escapeHtml(it.kindLabel)}</span>` +
      `<span class="palette-title">${escapeHtml(it.title)}</span>` +
      `<span class="palette-sub mono">${escapeHtml(it.sub || '')}</span>`;
    btn.addEventListener('click', () => {
      closeQuickPalette();
      it.action?.();
    });
    listEl.appendChild(btn);
  });
}

async function openQuickPalette() {
  const overlay = $('palette-overlay');
  if (!overlay) return;
  paletteOpen = true;
  paletteSelectedIdx = 0;
  overlay.hidden = false;
  if (!allHosts.length) {
    try { allHosts = await invoke('host_list'); } catch (e) {}
  }
  try { paletteSnippetsCache = await invoke('snippet_list'); } catch (e) { paletteSnippetsCache = []; }
  const inp = $('palette-input');
  if (inp) {
    inp.value = '';
    renderPaletteList();
    setTimeout(() => inp.focus(), 20);
  } else {
    renderPaletteList();
  }
}

function closeQuickPalette() {
  paletteOpen = false;
  const overlay = $('palette-overlay');
  if (overlay) overlay.hidden = true;
}

$('btn-quick-palette')?.addEventListener('click', openQuickPalette);
$('palette-overlay')?.addEventListener('mousedown', e => {
  if (e.target === $('palette-overlay')) closeQuickPalette();
});
$('palette-input')?.addEventListener('input', () => { paletteSelectedIdx = 0; renderPaletteList(); });
$('palette-input')?.addEventListener('keydown', e => {
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    if (paletteItems.length) { paletteSelectedIdx = (paletteSelectedIdx + 1) % paletteItems.length; renderPaletteList(); }
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    if (paletteItems.length) { paletteSelectedIdx = (paletteSelectedIdx - 1 + paletteItems.length) % paletteItems.length; renderPaletteList(); }
  } else if (e.key === 'Enter') {
    e.preventDefault();
    const it = paletteItems[paletteSelectedIdx];
    if (it) { closeQuickPalette(); it.action?.(); }
  } else if (e.key === 'Escape') {
    e.preventDefault();
    closeQuickPalette();
  }
});

/* ================= 轻量无 Agent 服务器运维面板 ================= */
let opsKind = 'procs';
let opsRawText = '';
let opsRev = 0;
let opsSessionId = null;

function renderOpsFiltered() {
  const outEl = $('ops-output');
  if (!outEl) return;
  const q = ($('ops-filter')?.value || '').trim().toLowerCase();
  if (!opsRawText) { outEl.textContent = '（无输出）'; return; }
  if (opsRawText.trim() === '__NO_DOCKER__') { outEl.textContent = '未检测到 Docker CLI。'; return; }
  if (opsRawText.trim() === '__NO_SYSTEMD__') { outEl.textContent = '未检测到 systemctl / systemd。'; return; }
  if (!q) { outEl.textContent = opsRawText; return; }
  const lines = opsRawText.split(/\r?\n/);
  const filtered = lines.filter((line, idx) => (opsKind === 'procs' && idx === 0) || line.toLowerCase().includes(q));
  outEl.textContent = filtered.length ? filtered.join('\n') : '（无匹配行）';
}

async function loadOpsKind(kind = opsKind) {
  opsKind = kind;
  document.querySelectorAll('.ops-tab').forEach(b => b.classList.toggle('active', b.dataset.opsKind === opsKind));
  const outEl = $('ops-output');
  const statusEl = $('ops-status');
  if (!opsSessionId) return;
  const myRev = ++opsRev;
  if (outEl) outEl.textContent = '正在采集…';
  if (statusEl) statusEl.textContent = '正在通过当前 SSH 会话执行只读巡检…';
  try {
    const text = await invoke('ops_inspect', { sessionId: opsSessionId, kind: opsKind });
    if (myRev !== opsRev) return;
    opsRawText = text || '';
    renderOpsFiltered();
    const now = new Date();
    const p = n => String(n).padStart(2, '0');
    if (statusEl) statusEl.textContent = `已刷新 ${p(now.getHours())}:${p(now.getMinutes())}:${p(now.getSeconds())}（只读无 Agent）`;
  } catch (err) {
    if (myRev !== opsRev) return;
    opsRawText = '';
    if (outEl) outEl.textContent = `采集失败：${err}`;
    if (statusEl) statusEl.textContent = '巡检失败';
  }
}

function openOpsPanel() {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  if (!sess || sess.disconnected || sess.meta?.kind !== 'saved' || sess.meta?.interactiveOnly) {
    showToast('仅对已保存 SSH 主机会话可用（堡垒机仅交互模式不支持）', 'info');
    return;
  }
  const overlay = $('ops-modal-overlay');
  if (!overlay) return;
  opsSessionId = activeSessionId;
  if ($('ops-host-pill')) $('ops-host-pill').textContent = sess.name;
  if ($('ops-filter')) $('ops-filter').value = '';
  overlay.hidden = false;
  loadOpsKind(opsKind);
}

function closeOpsPanel() {
  opsRev += 1;
  opsSessionId = null;
  const overlay = $('ops-modal-overlay');
  if (overlay) overlay.hidden = true;
}

$('btn-mon-ops')?.addEventListener('click', openOpsPanel);
$('ops-close-btn')?.addEventListener('click', closeOpsPanel);
$('ops-refresh-btn')?.addEventListener('click', () => loadOpsKind(opsKind));
$('ops-filter')?.addEventListener('input', renderOpsFiltered);
$('ops-modal-overlay')?.addEventListener('mousedown', e => { if (e.target === $('ops-modal-overlay')) closeOpsPanel(); });
document.querySelectorAll('.ops-tab').forEach(btn => {
  btn.addEventListener('click', () => loadOpsKind(btn.dataset.opsKind));
});

$('btn-term-batch')?.addEventListener('click', () => toggleBatchBar());
$('batch-close-btn')?.addEventListener('click', () => toggleBatchBar(false));
$('batch-sel-all')?.addEventListener('click', () => {
  batchSelectedIds.clear();
  getLiveBatchSessions().forEach(([sid]) => batchSelectedIds.add(sid));
  renderBatchBar();
});
$('batch-sel-ws')?.addEventListener('click', () => {
  batchSelectedIds.clear();
  const pool = paneIds.length > 1 ? paneIds : (activeSessionId ? [activeSessionId] : []);
  pool.forEach(sid => {
    const sv = sessions.get(sid);
    if (sv && !sv.disconnected && !sv.manualClose) batchSelectedIds.add(sid);
  });
  renderBatchBar();
});
$('batch-sel-none')?.addEventListener('click', () => {
  batchSelectedIds.clear();
  renderBatchBar();
});
$('batch-send-raw')?.addEventListener('click', () => executeBatchCommand(false));
$('batch-send-exec')?.addEventListener('click', () => executeBatchCommand(true));
$('batch-cmd-input')?.addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
    e.preventDefault();
    executeBatchCommand(true);
  } else if (e.key === 'Escape') {
    e.preventDefault();
    toggleBatchBar(false);
  }
});

const autoReconnectState = new Map(); // sid -> { timer, remaining, attempt }
const MAX_AUTO_RECONNECT = 3;

function cancelAutoReconnect(sid) {
  const st = autoReconnectState.get(sid);
  if (!st) return;
  clearInterval(st.timer);
  autoReconnectState.delete(sid);
  if (sid === activeSessionId) syncReconnectBanner();
}

function scheduleAutoReconnect(sid) {
  const s = sessions.get(sid);
  if (!s || s.manualClose || !s.disconnected || s.meta?.kind === 'bastion') return;
  if (autoReconnectState.has(sid)) return;
  const attempt = (s._reconnectAttempt || 0) + 1;
  if (attempt > MAX_AUTO_RECONNECT) return;
  const delaySec = attempt * 5;
  const entry = { timer: null, remaining: delaySec, attempt };
  autoReconnectState.set(sid, entry);
  entry.timer = setInterval(async () => {
    entry.remaining -= 1;
    if (entry.remaining <= 0) {
      clearInterval(entry.timer);
      autoReconnectState.delete(sid);
      const cur = sessions.get(sid);
      if (!cur || cur.manualClose || !cur.disconnected) return;
      await reconnectSessionById(sid, attempt);
      return;
    }
    if (sid === activeSessionId) syncReconnectBanner();
  }, 1000);
  if (sid === activeSessionId) syncReconnectBanner();
}

function syncReconnectBanner() {
  const bar = $('reconnect-banner');
  if (!bar) return;
  const cur = activeSessionId ? sessions.get(activeSessionId) : null;
  const show = !!(cur && cur.disconnected && $('term-view')?.classList.contains('active'));
  bar.hidden = !show;
  const st = activeSessionId ? autoReconnectState.get(activeSessionId) : null;
  const cancelAutoBtn = $('btn-reconnect-cancel-auto');
  if (cancelAutoBtn) cancelAutoBtn.hidden = !st;
  if (show && $('reconnect-text')) {
    $('reconnect-text').textContent = st
      ? `「${cur.name}」连接已断开，将于 ${st.remaining}s 后自动重连（第 ${st.attempt}/${MAX_AUTO_RECONNECT} 次）`
      : `「${cur.name}」连接已断开，已保留历史输出`;
  }
}

async function reconnectSessionById(oldId, nextAttempt = 0) {
  const cur = sessions.get(oldId);
  if (!cur) return null;
  cancelAutoReconnect(oldId);
  if (cur.meta?.kind === 'bastion') {
    showToast('堡垒机一次性票据已消费，请重新从堡垒机拉起', 'info');
    return null;
  }
  const oldIdx = paneIds.indexOf(oldId);
  const inSplit = paneIds.length > 1 && oldIdx !== -1;
  const oldName = cur.name;
  const oldCustom = !!cur.customName;
  const newId = await duplicateSession(oldId, { preserveSplit: inSplit });
  if (newId) {
    if (inSplit) {
      paneIds = paneIds.map(pid => (pid === oldId ? newId : pid));
      if (maximizedPaneId === oldId) maximizedPaneId = newId;
      activeSessionId = newId;
      switchView('term');
      applySplitLayout();
    }
    await closeSession(oldId);
    const ns = sessions.get(newId);
    if (ns && oldName && ns.name !== oldName) {
      const conflict = [...sessions.entries()].some(([sid, sv]) => sid !== newId && sv.name === oldName);
      if (!conflict) {
        renameSession(newId, oldName);
        ns.customName = oldCustom;
      }
    }
    if (inSplit) applySplitLayout();
  } else if (nextAttempt > 0 && nextAttempt < MAX_AUTO_RECONNECT && sessions.has(oldId)) {
    const s = sessions.get(oldId);
    if (s) s._reconnectAttempt = nextAttempt;
    scheduleAutoReconnect(oldId);
  }
  return newId;
}

$('btn-reconnect-cancel-auto')?.addEventListener('click', () => {
  if (activeSessionId) cancelAutoReconnect(activeSessionId);
});

$('btn-reconnect-now')?.addEventListener('click', async () => {
  if (activeSessionId) await reconnectSessionById(activeSessionId, 0);
});

$('set-auto-copy')?.addEventListener('change', e => {
  appSettings.autoCopySelect = e.target.checked;
  saveSetting('autoCopySelect', String(appSettings.autoCopySelect));
});
$('set-auto-reconnect')?.addEventListener('change', e => {
  appSettings.autoReconnect = e.target.checked;
  saveSetting('autoReconnect', String(appSettings.autoReconnect));
});

$('btn-reconnect-close')?.addEventListener('click', () => {
  if (activeSessionId) closeSession(activeSessionId);
});

// ---- 终端内查找浮层 ----
let findMatches = [];
let findIndex = -1;
let findCaseSensitive = false;

function openTermFindBar() {
  const bar = $('term-find-bar');
  if (!bar) return;
  bar.hidden = false;
  const inp = $('term-find-input');
  if (inp) {
    inp.focus();
    inp.select();
    runTermFind(0);
  }
}

function closeTermFindBar() {
  const bar = $('term-find-bar');
  if (bar) bar.hidden = true;
  if (activeSessionId) sessions.get(activeSessionId)?.term.focus();
}

function collectTermMatches(term, query, caseSensitive) {
  const buf = term.buffer?.active;
  if (!buf || !query) return [];
  const needle = caseSensitive ? query : query.toLowerCase();
  const matches = [];
  for (let row = 0; row < buf.length; row++) {
    const lineObj = buf.getLine(row);
    if (!lineObj) continue;
    const raw = lineObj.translateToString(true);
    const hay = caseSensitive ? raw : raw.toLowerCase();
    let idx = 0;
    while (idx <= hay.length - needle.length) {
      const pos = hay.indexOf(needle, idx);
      if (pos === -1) break;
      matches.push({ row, col: pos, len: query.length });
      idx = pos + Math.max(1, needle.length);
      if (matches.length >= 2000) return matches;
    }
  }
  return matches;
}

function jumpTermMatch(delta) {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  const countEl = $('term-find-count');
  if (!sess || !findMatches.length) {
    if (countEl) countEl.textContent = '0/0';
    return;
  }
  findIndex = (findIndex + delta + findMatches.length) % findMatches.length;
  const m = findMatches[findIndex];
  sess.term.select(m.col, m.row, m.len);
  sess.term.scrollToLine(Math.max(0, m.row - 4));
  if (countEl) countEl.textContent = `${findIndex + 1}/${findMatches.length}`;
}

function runTermFind(delta = 0) {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  const q = $('term-find-input')?.value || '';
  if (!sess || !q) {
    findMatches = [];
    findIndex = -1;
    if ($('term-find-count')) $('term-find-count').textContent = '0/0';
    sess?.term.clearSelection();
    return;
  }
  findMatches = collectTermMatches(sess.term, q, findCaseSensitive);
  if (!findMatches.length) {
    findIndex = -1;
    if ($('term-find-count')) $('term-find-count').textContent = '0/0';
    sess.term.clearSelection();
    return;
  }
  findIndex = delta === 0 ? findMatches.length - 1 : findIndex;
  jumpTermMatch(delta === 0 ? 0 : delta);
}

$('btn-term-find')?.addEventListener('click', openTermFindBar);
$('term-find-close')?.addEventListener('click', closeTermFindBar);
$('term-find-prev')?.addEventListener('click', () => jumpTermMatch(-1));
$('term-find-next')?.addEventListener('click', () => jumpTermMatch(1));
$('term-find-case')?.addEventListener('click', () => {
  findCaseSensitive = !findCaseSensitive;
  $('term-find-case')?.classList.toggle('active', findCaseSensitive);
  runTermFind(0);
});
$('term-find-input')?.addEventListener('input', () => runTermFind(0));
$('term-find-input')?.addEventListener('keydown', e => {
  if (e.key === 'Enter') { e.preventDefault(); jumpTermMatch(e.shiftKey ? -1 : 1); }
  else if (e.key === 'Escape') { e.preventDefault(); closeTermFindBar(); }
});

// ---- 导出当前终端完整输出为日志文件 ----
$('btn-term-export')?.addEventListener('click', async () => {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  if (!sess) return;
  const buf = sess.term.buffer?.active;
  if (!buf) return;
  const lines = [];
  for (let i = 0; i < buf.length; i++) {
    const l = buf.getLine(i);
    if (l) lines.push(l.translateToString(true));
  }
  while (lines.length && lines[lines.length - 1] === '') lines.pop();
  const safeName = (sess.name || 'session').replace(/[^a-zA-Z0-9._-]+/g, '_');
  const d = new Date();
  const p = n => String(n).padStart(2, '0');
  const stamp = `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}_${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
  const filename = `termix_${safeName}_${stamp}.log`;
  try {
    const saved = await invoke('save_terminal_log', { filename, content: lines.join('\n') + '\n' });
    showToast(`已导出日志：${saved}`, 'info');
  } catch (e) {
    showToast(`导出失败：${e}`);
  }
});

// ---- 清屏 ----
$('btn-term-clear')?.addEventListener('click', () => {
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  if (!sess) return;
  sess.term.clear();
  sess.term.focus();
});

// ---- 一键导入 ~/.ssh/config ----
$('btn-import-ssh-config')?.addEventListener('click', async () => {
  let entries = [];
  try {
    entries = await invoke('ssh_config_preview');
  } catch (e) {
    showToast(String(e));
    return;
  }
  if (!entries.length) {
    showToast('~/.ssh/config 中未解析到可导入的主机', 'info');
    return;
  }
  const existingKeys = new Set(allHosts.map(h => `${h.hostname}:${h.port}:${h.username}`));
  const rowsHtml = entries.map((en, idx) => {
    const k = `${en.hostname}:${en.port}:${en.username}`;
    const exists = existingKeys.has(k);
    return (
      `<label class="sshcfg-row${exists ? ' exists' : ''}">` +
      `<input type="checkbox" class="sshcfg-chk" data-idx="${idx}" ${exists ? '' : 'checked'}>` +
      `<div class="sshcfg-meta">` +
      `<span class="sshcfg-label">${escapeHtml(en.label)}${exists ? ' <span class="pill">已存在</span>' : ''}</span>` +
      `<span class="sshcfg-sub">${escapeHtml(en.username)}@${escapeHtml(en.hostname)}:${en.port}${en.key_path ? ' · key' : ''}</span>` +
      `</div></label>`
    );
  }).join('');
  openSubModal(
    `导入 ~/.ssh/config（共 ${entries.length} 项）`,
    `<div style="font-size:12px;color:var(--text-muted);margin-bottom:8px">勾选需要导入的主机，将归入「SSH Config」分组：</div><div class="sshcfg-list">${rowsHtml}</div>`,
    '导入选中项',
    async () => {
      const chks = [...document.querySelectorAll('.sshcfg-chk:checked')];
      if (!chks.length) { closeSubModal(); return; }
      let ok = 0;
      for (const chk of chks) {
        const en = entries[parseInt(chk.dataset.idx, 10)];
        if (!en) continue;
        try {
          await invoke('host_save', {
            input: {
              id: null,
              label: en.label,
              group_name: 'SSH Config',
              hostname: en.hostname,
              port: en.port,
              username: en.username,
              auth_type: en.key_path ? 'key' : 'password',
              key_path: en.key_path || null,
              secret: null,
            },
          });
          ok++;
        } catch (e) {}
      }
      closeSubModal();
      await refreshHosts();
      showToast(`已导入 ${ok} 台主机`, 'info');
    }
  );
});

/* ================= 关键词高亮 / 实时服务器监控 / JSON 备份 ================= */
let highlightEnabled = false;
const KW_ERR_RE = /\b(ERROR|FATAL|CRITICAL|Exception|Traceback|FAILED|PANIC)\b/g;
const KW_WARN_RE = /\b(WARN|WARNING|DEPRECATED|TIMEOUT)\b/g;
const KW_OK_RE = /\b(SUCCESS|PASSED|ACTIVE|READY|OK)\b/g;
const KW_IP_RE = /\b((?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(?:25[0-5]|2[0-4]\d|1?\d?\d)){3})\b/g;

const highlightRules = [
  [KW_ERR_RE, '#f87171'], [KW_WARN_RE, '#fbbf24'],
  [KW_OK_RE, '#34d399'], [KW_IP_RE, '#22d3ee'],
];

// 只装饰可见的普通缓冲区，跳过应用程序已着色的单元格。
function installHighlights(term) {
  let frame = null;
  let markers = new Map();
  function render() {
    frame = null;
    const buffer = term.buffer.active;
    const next = new Map();
    if (highlightEnabled && buffer.type === 'normal') {
      for (let y = buffer.viewportY; y < buffer.viewportY + term.rows; y++) {
        const line = buffer.getLine(y);
        if (!line) continue;
        const text = line.translateToString(true);
        let columns;
        for (const [pattern, foregroundColor] of highlightRules) {
          for (const match of text.matchAll(pattern)) {
            // JS 下标按 UTF-16 计数，终端列需要考虑中文宽字符和组合字符。
            if (!columns) {
              columns = [];
              for (let col = 0; col < line.length && columns.length < text.length; col++) {
                const cell = line.getCell(col);
                if (!cell?.getWidth()) continue;
                const count = cell.getChars().length || 1;
                for (let i = 0; i < count; i++) columns.push(col);
              }
            }
            const x = columns[match.index];
            const width = match[0].length;
            if (x == null || columns[match.index + width - 1] !== x + width - 1) continue;
            let plain = true;
            for (let i = x; i < x + width; i++) {
              if (!line.getCell(i)?.isAttributeDefault()) { plain = false; break; }
            }
            if (!plain) continue;
            const key = [y, x, width, foregroundColor].join('/');
            let marker = markers.get(key);
            if (!marker || marker.isDisposed || marker.line !== y) {
              marker = term.registerMarker(y - buffer.baseY - buffer.cursorY);
              if (!marker) continue;
              term.registerDecoration({ marker, x, width, foregroundColor });
            }
            next.set(key, marker);
          }
        }
      }
    }
    for (const [key, marker] of markers) {
      if (next.get(key) !== marker) marker.dispose();
    }
    markers = next;
  }
  function schedule() {
    if (frame == null && (highlightEnabled || markers.size)) frame = requestAnimationFrame(render);
  }
  const listeners = [term.onWriteParsed(schedule), term.onResize(schedule), term.onScroll(schedule)];
  return {
    schedule,
    dispose() {
      listeners.forEach(listener => listener.dispose());
      if (frame != null) cancelAnimationFrame(frame);
      for (const marker of markers.values()) marker.dispose();
      markers.clear();
    },
  };
}

function syncHighlightUI() {
  sessions.forEach(s => s.highlights?.schedule());
  $('btn-term-highlight')?.classList.toggle('active', highlightEnabled);
}
$('btn-term-highlight')?.addEventListener('click', () => {
  highlightEnabled = !highlightEnabled;
  saveSetting('highlightEnabled', String(highlightEnabled));
  syncHighlightUI();
  showToast(highlightEnabled ? '已开启终端关键词高亮（ERROR/WARN/OK/IP）' : '已关闭关键词高亮', 'info');
});

// ---- 实时服务器监控条 ----
let monitorEnabled = false;
let monitorTimer = null;
let monitorPrevSample = null;
let monitorPrevTs = 0;
let monitorRun = null;

function resetMonitor() {
  monitorPrevSample = null;
  monitorPrevTs = 0;
  for (const metric of ['cpu', 'mem', 'disk', 'load', 'net', 'up']) {
    const el = $('mon-' + metric + '-val');
    if (el) el.textContent = '--';
    setMonBar('mon-' + metric + '-bar', 0);
  }
}

function stopMonitorTimer() {
  if (monitorTimer) {
    clearInterval(monitorTimer);
    monitorTimer = null;
  }
}

function setMonBar(barId, pct) {
  const el = $(barId);
  if (!el) return;
  const clamped = Math.max(0, Math.min(100, Math.round(pct)));
  el.style.width = `${clamped}%`;
  el.classList.toggle('high', clamped >= 85);
  el.classList.toggle('warn', clamped >= 65 && clamped < 85);
}

function fmtUptime(sec) {
  if (!sec) return '--';
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  return d > 0 ? `${d}d ${h}h` : (h > 0 ? `${h}h ${m}m` : `${m}m`);
}

function fmtRate(bps) {
  if (bps < 1024) return `${Math.round(bps)}B/s`;
  if (bps < 1048576) return `${(bps / 1024).toFixed(1)}K/s`;
  return `${(bps / 1048576).toFixed(1)}M/s`;
}

async function pollMonitorOnce(run) {
  if (run !== monitorRun || run.busy || run.sessionId !== activeSessionId) return;
  run.busy = true;
  try {
    const s = await invoke('monitor_sample', { sessionId: run.sessionId });
    if (run !== monitorRun || run.sessionId !== activeSessionId) return;
    if (!s) return resetMonitor();
    const now = Date.now();
    if (monitorPrevSample && monitorPrevTs > 0) {
      const dt = Math.max(0.5, (now - monitorPrevTs) / 1000);
      const dTot = Math.max(0, s.cpu_total - monitorPrevSample.cpu_total);
      const dIdle = Math.max(0, s.cpu_idle - monitorPrevSample.cpu_idle);
      const cpuPct = dTot > 0 ? ((dTot - dIdle) / dTot) * 100 : 0;
      setMonBar('mon-cpu-bar', cpuPct);
      if ($('mon-cpu-val')) $('mon-cpu-val').textContent = `${Math.round(cpuPct)}%`;

      const rxRate = Math.max(0, s.rx_bytes - monitorPrevSample.rx_bytes) / dt;
      const txRate = Math.max(0, s.tx_bytes - monitorPrevSample.tx_bytes) / dt;
      if ($('mon-net-val')) $('mon-net-val').textContent = `↓${fmtRate(rxRate)} ↑${fmtRate(txRate)}`;
    }
    if (s.mem_total_kb > 0) {
      const usedKb = Math.max(0, s.mem_total_kb - s.mem_avail_kb);
      const memPct = (usedKb / s.mem_total_kb) * 100;
      setMonBar('mon-mem-bar', memPct);
      if ($('mon-mem-val')) $('mon-mem-val').textContent = `${(usedKb / 1048576).toFixed(1)}/${(s.mem_total_kb / 1048576).toFixed(1)}G`;
    }
    setMonBar('mon-disk-bar', s.disk_pct);
    if ($('mon-disk-val')) $('mon-disk-val').textContent = `${s.disk_pct}%`;
    if ($('mon-load-val')) $('mon-load-val').textContent = s.load || '--';
    if ($('mon-up-val')) $('mon-up-val').textContent = fmtUptime(s.uptime_secs);
    monitorPrevSample = s;
    monitorPrevTs = now;
  } catch (e) {
    if (run === monitorRun) resetMonitor();
  } finally {
    run.busy = false;
  }
}

function syncMonitorUI() {
  const bar = $('monitor-bar');
  const btn = $('btn-term-monitor');
  const sess = activeSessionId ? sessions.get(activeSessionId) : null;
  const supported = !!(sess && !sess.disconnected && !sess.manualClose && sess.meta?.kind === 'saved' && sess.meta?.host?.id && !sess.meta?.interactiveOnly);
  if (btn) {
    btn.classList.toggle('active', monitorEnabled && supported);
    btn.disabled = !supported;
    btn.title = supported ? '开关实时服务器监控条（CPU/内存/磁盘/网速）' : '仅对已保存主机 SSH 会话可用（堡垒机仅交互模式自动禁用）';
  }
  const sessionId = monitorEnabled && supported && $('term-view')?.classList.contains('active')
    ? activeSessionId : null;
  if (bar) bar.hidden = !sessionId;
  if ((monitorRun?.sessionId ?? null) === sessionId) return;
  stopMonitorTimer();
  monitorRun = null;
  resetMonitor();
  requestAnimationFrame(() => paneIds.forEach(id => sessions.get(id)?.fit.fit()));
  if (sessionId) {
    const run = { sessionId, busy: false };
    monitorRun = run;
    pollMonitorOnce(run);
    monitorTimer = setInterval(() => pollMonitorOnce(run), 3000);
  }
}

$('btn-term-monitor')?.addEventListener('click', () => {
  monitorEnabled = !monitorEnabled;
  syncMonitorUI();
});

// ---- 终端日志按日期自动轮转与总容量上限（默认 500 MB） ----
async function refreshTermLogUI() {
  const statusEl = $('autolog-status');
  if (!statusEl) return;
  try {
    const st = await invoke('term_log_status');
    if ($('set-autolog-enabled')) $('set-autolog-enabled').checked = !!st.enabled;
    if ($('set-autolog-max-mb')) $('set-autolog-max-mb').value = String(st.max_mb || 500);
    statusEl.textContent = `当前占用：${formatBytes(st.total_bytes || 0)} / ${st.max_mb || 500} MB（${st.file_count || 0} 个文件）· ${st.dir || ''}`;
  } catch (err) {
    statusEl.textContent = `读取日志状态失败：${err}`;
  }
}

async function saveTermLogConfig() {
  const enabled = !!$('set-autolog-enabled')?.checked;
  const rawMb = parseInt($('set-autolog-max-mb')?.value, 10);
  if (!Number.isFinite(rawMb) || rawMb < 10 || rawMb > 10240) {
    showToast('日志总容量上限必须在 10 MB 到 10240 MB 之间');
    return;
  }
  try {
    const st = await invoke('term_log_update_config', { enabled, maxMb: rawMb });
    if ($('autolog-status')) {
      $('autolog-status').textContent = `当前占用：${formatBytes(st.total_bytes || 0)} / ${st.max_mb} MB（${st.file_count || 0} 个文件）· ${st.dir || ''}`;
    }
    showToast(`自动日志已${st.enabled ? '启用' : '关闭'}，容量上限 ${st.max_mb} MB`, 'info');
  } catch (err) {
    showToast(`保存日志设置失败：${err}`);
  }
}

$('set-autolog-enabled')?.addEventListener('change', saveTermLogConfig);
$('btn-autolog-save')?.addEventListener('click', saveTermLogConfig);
$('btn-autolog-open')?.addEventListener('click', async () => {
  try { await invoke('term_log_open_dir'); } catch (err) { showToast(`打开目录失败：${err}`); }
});
$('btn-autolog-clear')?.addEventListener('click', async () => {
  const ok = await showConfirm({
    title: '清空自动保存的终端日志？',
    message: '将删除日志目录下的全部 .log 文件（不可恢复）。',
    confirmText: '清空',
    cancelText: '取消',
    danger: true,
  });
  if (!ok) return;
  try {
    const count = await invoke('term_log_clear');
    await refreshTermLogUI();
    showToast(`已清空 ${count} 个日志文件`, 'info');
  } catch (err) {
    showToast(`清空失败：${err}`);
  }
});

// ---- 主机簿 / Snippets JSON 备份导出与导入（支持 AES-256-GCM 加密备份） ----
function isEncryptedBackupText(text) {
  try {
    const parsed = JSON.parse(String(text || ''));
    return parsed?.format === 'termix-encrypted-backup-v1';
  } catch {
    return false;
  }
}

$('btn-backup-export')?.addEventListener('click', () => {
  const includeSecrets = !!$('backup-inc-secrets')?.checked;
  const warnHtml = includeSecrets
    ? '<div style="font-size:12px;color:#fbbf24;margin-bottom:10px">已勾选「含密码」。强烈建议设置备份加密密码（AES-256-GCM + Argon2id），留空将以明文 JSON 导出。</div>'
    : '<div style="font-size:12px;color:var(--text-muted);margin-bottom:10px">可选设置加密密码保护备份文件（至少 6 位）；留空则导出未加密 JSON（不含密码）。</div>';
  openSubModal(
    '导出备份',
    warnHtml +
    '<label>备份加密密码（可选）<input id="bak-exp-pw" type="password" autocomplete="new-password" placeholder="留空则导出明文 JSON"></label>' +
    '<label>确认密码<input id="bak-exp-pw2" type="password" autocomplete="new-password" placeholder="再次输入加密密码"></label>',
    '导出',
    async () => {
      const pw = $('bak-exp-pw')?.value || '';
      const pw2 = $('bak-exp-pw2')?.value || '';
      if (pw && pw.length < 6) {
        showToast('备份加密密码至少需要 6 个字符');
        return;
      }
      if (pw !== pw2) {
        showToast('两次输入的备份密码不一致');
        return;
      }
      if (!pw && includeSecrets) {
        const ok = await showConfirm({
          title: '确认明文导出密码？',
          message: '未设置备份加密密码，主机密码与私钥口令将以明文写入 JSON 文件。',
          confirmText: '仍要明文导出',
          cancelText: '返回设置密码',
          danger: true,
        });
        if (!ok) return;
      }
      try {
        const savedPath = await invoke('backup_export', {
          includeSecrets,
          passphrase: pw || null,
        });
        closeSubModal();
        showToast(
          `备份已导出：${savedPath}${pw ? '（AES-256-GCM 已加密）' : includeSecrets ? '（明文含密码，请妥善保管）' : '（已脱敏不含密码）'}`,
          'info'
        );
      } catch (err) {
        showToast(`导出失败：${err}`);
      }
    }
  );
  setTimeout(() => $('bak-exp-pw')?.focus(), 50);
});

$('btn-backup-import')?.addEventListener('click', () => $('backup-file-input')?.click());
$('backup-file-input')?.addEventListener('change', async e => {
  const file = e.target.files?.[0];
  e.target.value = '';
  if (!file) return;
  try {
    const jsonText = await file.text();
    if (isEncryptedBackupText(jsonText)) {
      openSubModal(
        '解密加密备份',
        '<div style="font-size:12px;color:var(--text-muted);margin-bottom:10px">检测到 AES-256-GCM 加密备份文件（<code>.enc.json</code>），请输入导出时设置的密码。</div>' +
        '<label>备份密码<input id="bak-imp-pw" type="password" autocomplete="off" placeholder="输入备份解密密码"></label>',
        '解密并导入',
        async () => {
          const pw = $('bak-imp-pw')?.value || '';
          if (!pw) { showToast('请输入备份密码'); return; }
          try {
            const res = await invoke('backup_import', { jsonText, passphrase: pw });
            closeSubModal();
            await refreshHosts();
            showToast(`加密备份导入完成：新增分组 ${res.groups_added}、主机 ${res.hosts_added}、Snippets ${res.snippets_added}`, 'info');
          } catch (err) {
            showToast(`导入失败：${err}`);
          }
        }
      );
      setTimeout(() => {
        const inp = $('bak-imp-pw');
        inp?.focus();
        inp?.addEventListener('keydown', ev => {
          if (ev.key === 'Enter') { ev.preventDefault(); $('sub-modal-ok')?.click(); }
        });
      }, 50);
      return;
    }
    const res = await invoke('backup_import', { jsonText, passphrase: null });
    await refreshHosts();
    showToast(`导入完成：新增分组 ${res.groups_added}、主机 ${res.hosts_added}、Snippets ${res.snippets_added}`, 'info');
  } catch (err) {
    showToast(`导入失败：${err}`);
  }
});

/* ---- 主机列表 CSV 批量导入 / 导出（RFC-4180，兼容 Excel UTF-8 BOM，不含密码） ---- */
function csvEscapeCell(val) {
  const s = val == null ? '' : String(val);
  // 防 Excel 公式注入（以 = + - @ 开头的文本加上单引号前缀）
  const safe = /^[=+\-@\t\r]/.test(s) ? `'${s}` : s;
  return /[",\r\n]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe;
}

function parseCsvRows(text) {
  const src = String(text || '').replace(/^\uFEFF/, '');
  const rows = [];
  let row = [];
  let cell = '';
  let inQuotes = false;
  for (let i = 0; i < src.length; i++) {
    const ch = src[i];
    if (inQuotes) {
      if (ch === '"') {
        if (src[i + 1] === '"') { cell += '"'; i++; }
        else inQuotes = false;
      } else {
        cell += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === ',') {
      row.push(cell);
      cell = '';
    } else if (ch === '\r' || ch === '\n') {
      if (ch === '\r' && src[i + 1] === '\n') i++;
      row.push(cell);
      if (row.some(c => c.trim() !== '')) rows.push(row);
      row = [];
      cell = '';
    } else {
      cell += ch;
    }
  }
  row.push(cell);
  if (row.some(c => c.trim() !== '')) rows.push(row);
  return rows;
}

function buildHostsCsv(hosts = allHosts) {
  const header = ['label', 'group', 'hostname', 'port', 'username', 'auth_type', 'key_path', 'starred', 'tag', 'tag_color', 'forward_agent', 'tmux_session'];
  const lines = [header.join(',')];
  hosts.forEach(h => {
    const hm = getHostMeta(h.id);
    lines.push([
      h.label || '',
      h.group_name || '默认',
      h.hostname || '',
      h.port || 22,
      h.username || 'root',
      h.auth_type || 'password',
      h.key_path || '',
      hm.starred ? '1' : '0',
      hm.tag || '',
      hm.color || '',
      h.forward_agent ? '1' : '0',
      h.tmux_session || '',
    ].map(csvEscapeCell).join(','));
  });
  return '\uFEFF' + lines.join('\r\n') + '\r\n';
}

function parseHostsCsv(csvText) {
  const rows = parseCsvRows(csvText);
  if (rows.length < 2) return [];
  const headers = rows[0].map(h => h.trim().toLowerCase());
  const idx = name => headers.indexOf(name);
  const iHost = idx('hostname') !== -1 ? idx('hostname') : idx('host');
  if (iHost === -1) return [];
  const items = [];
  for (let r = 1; r < rows.length; r++) {
    const cols = rows[r];
    const get = name => {
      const i = idx(name);
      return i === -1 ? '' : String(cols[i] ?? '').trim();
    };
    const hostname = String(cols[iHost] ?? '').trim();
    if (!hostname) continue;
    const rawPort = parseInt(get('port'), 10);
    const port = Number.isFinite(rawPort) && rawPort > 0 && rawPort <= 65535 ? rawPort : 22;
    const authRaw = get('auth_type').toLowerCase();
    const keyPath = get('key_path');
    const auth_type = authRaw === 'agent'
      ? 'agent'
      : (authRaw === 'keyboard_interactive' || authRaw === 'mfa' || authRaw === 'kbd-interactive')
        ? 'keyboard_interactive'
        : (authRaw === 'key' || (!!keyPath && authRaw !== 'password') ? 'key' : 'password');
    const starredRaw = get('starred').toLowerCase();
    const fwdRaw = get('forward_agent').toLowerCase();
    items.push({
      label: get('label') || hostname,
      group_name: get('group') || get('group_name') || '默认',
      hostname,
      port,
      username: get('username') || get('user') || 'root',
      auth_type,
      key_path: auth_type === 'key' ? (keyPath || null) : null,
      forward_agent: fwdRaw === '1' || fwdRaw === 'true' || fwdRaw === 'yes',
      tmux_session: get('tmux_session') || null,
      starred: starredRaw === '1' || starredRaw === 'true' || starredRaw === 'yes',
      tag: get('tag'),
      tag_color: get('tag_color'),
    });
  }
  return items;
}

$('btn-csv-export')?.addEventListener('click', async () => {
  try {
    const hosts = await invoke('host_list');
    allHosts = hosts;
    const csv = buildHostsCsv(hosts);
    const d = new Date();
    const p = n => String(n).padStart(2, '0');
    const filename = `termix_hosts_${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}.csv`;
    const savedPath = await invoke('save_terminal_log', { filename, content: csv });
    showToast(`已导出 ${hosts.length} 台主机到 CSV：${savedPath}（不含密码）`, 'info');
  } catch (err) {
    showToast(`导出 CSV 失败：${err}`);
  }
});

$('btn-csv-import')?.addEventListener('click', () => $('csv-file-input')?.click());
$('csv-file-input')?.addEventListener('change', async e => {
  const file = e.target.files?.[0];
  e.target.value = '';
  if (!file) return;
  try {
    const text = await file.text();
    const parsed = parseHostsCsv(text);
    if (!parsed.length) {
      showToast('CSV 未解析到有效主机（需包含 hostname/host 表头）');
      return;
    }
    const existing = new Set(allHosts.map(h => `${h.hostname}:${h.port}:${h.username}`));
    let added = 0;
    let skipped = 0;
    for (const item of parsed) {
      const k = `${item.hostname}:${item.port}:${item.username}`;
      if (existing.has(k)) { skipped++; continue; }
      const newId = await invoke('host_save', {
        input: {
          id: null,
          label: item.label,
          group_name: item.group_name,
          hostname: item.hostname,
          port: item.port,
          username: item.username,
          auth_type: item.auth_type,
          key_path: item.key_path,
          jump_host_id: null,
          forward_agent: !!item.forward_agent,
          tmux_session: item.tmux_session || null,
          secret: null,
        },
      });
      existing.add(k);
      if (newId != null && (item.starred || item.tag)) {
        setHostMeta(newId, { starred: item.starred, tag: item.tag, color: item.tag_color || '#ef4444' });
      }
      added++;
    }
    await refreshHosts();
    showToast(`CSV 导入完成：新增 ${added} 台，跳过重复 ${skipped} 台`, 'info');
  } catch (err) {
    showToast(`导入 CSV 失败：${err}`);
  }
});

/* ================= 主密码静态加密（Argon2id + AES-256-GCM） ================= */
let vaultState = { enabled: false, unlocked: true };

function renderVaultUI() {
  const badge = $('vault-status-badge');
  const btnEnable = $('btn-vault-enable');
  const btnUnlock = $('btn-vault-unlock');
  const btnLock = $('btn-vault-lock');
  const btnChange = $('btn-vault-change');
  const btnDisable = $('btn-vault-disable');
  if (!badge) return;

  if (!vaultState.enabled) {
    badge.className = 'pill';
    badge.textContent = '未启用';
  } else if (vaultState.unlocked) {
    badge.className = 'pill ok';
    badge.textContent = '已启用 · 已解锁';
  } else {
    badge.className = 'pill warn';
    badge.textContent = '已启用 · 已锁定';
  }
  if (btnEnable) btnEnable.hidden = vaultState.enabled;
  if (btnUnlock) btnUnlock.hidden = !(vaultState.enabled && !vaultState.unlocked);
  if (btnLock) btnLock.hidden = !(vaultState.enabled && vaultState.unlocked);
  if (btnChange) btnChange.hidden = !vaultState.enabled;
  if (btnDisable) btnDisable.hidden = !vaultState.enabled;
}

async function refreshVaultStatus() {
  try {
    vaultState = await invoke('vault_status');
  } catch (e) {}
  renderVaultUI();
  return vaultState;
}

function openVaultUnlockModal({ onSuccess = null, title = '解锁凭据库' } = {}) {
  openSubModal(
    title,
    `<div style="font-size:12px;color:var(--text-muted);margin-bottom:10px">已启用主密码加密，请输入主密码以解锁本地 SSH 凭据。</div>` +
    `<label>主密码<input id="vault-unlock-pw" type="password" placeholder="输入主密码"></label>` +
    `<div id="vault-modal-err" style="color:#f87171;font-size:12px;margin-top:4px" hidden></div>`,
    '解锁',
    async () => {
      const pw = $('vault-unlock-pw')?.value || '';
      const errEl = $('vault-modal-err');
      if (!pw) {
        if (errEl) { errEl.textContent = '请输入主密码'; errEl.hidden = false; }
        return;
      }
      try {
        vaultState = await invoke('vault_unlock', { password: pw });
        renderVaultUI();
        closeSubModal();
        showToast('凭据库已解锁', 'info');
        if (onSuccess) await onSuccess();
      } catch (e) {
        if (errEl) { errEl.textContent = String(e); errEl.hidden = false; }
      }
    }
  );
  setTimeout(() => {
    const inp = $('vault-unlock-pw');
    if (inp) {
      inp.focus();
      inp.onkeydown = e => { if (e.key === 'Enter') $('sub-modal-ok')?.click(); };
    }
  }, 50);
}

$('btn-vault-enable')?.addEventListener('click', () => {
  openSubModal(
    '启用主密码加密',
    `<div style="font-size:12px;color:#fbbf24;margin-bottom:10px">⚠ 请牢记主密码！忘记主密码将无法恢复已保存的 SSH 密码与密钥口令。</div>` +
    `<label>新主密码（至少 6 位）<input id="vault-new-pw" type="password" placeholder="输入新主密码"></label>` +
    `<label>确认主密码<input id="vault-confirm-pw" type="password" placeholder="再次输入主密码"></label>` +
    `<div id="vault-modal-err" style="color:#f87171;font-size:12px;margin-top:4px" hidden></div>`,
    '启用加密',
    async () => {
      const pw1 = $('vault-new-pw')?.value || '';
      const pw2 = $('vault-confirm-pw')?.value || '';
      const errEl = $('vault-modal-err');
      if (pw1.length < 6) {
        if (errEl) { errEl.textContent = '主密码长度至少需要 6 位'; errEl.hidden = false; }
        return;
      }
      if (pw1 !== pw2) {
        if (errEl) { errEl.textContent = '两次输入的主密码不一致'; errEl.hidden = false; }
        return;
      }
      try {
        vaultState = await invoke('vault_enable', { password: pw1 });
        renderVaultUI();
        closeSubModal();
        showToast('已启用主密码静态加密，现有凭据已完成迁移', 'info');
      } catch (e) {
        if (errEl) { errEl.textContent = String(e); errEl.hidden = false; }
      }
    }
  );
  setTimeout(() => $('vault-new-pw')?.focus(), 50);
});

$('btn-vault-unlock')?.addEventListener('click', () => openVaultUnlockModal());

$('btn-vault-lock')?.addEventListener('click', async () => {
  try {
    vaultState = await invoke('vault_lock');
    sessions.forEach(s => {
      if (s.meta?.kind === 'quick' && s.meta?.auth?.type === 'password') {
        s.meta.auth = { ...s.meta.auth, password: '' };
      }
    });
    renderVaultUI();
    showToast('凭据库已锁定（快速连接内存密码已清除）', 'info');
  } catch (e) {
    showToast(String(e));
  }
});

$('btn-vault-change')?.addEventListener('click', () => {
  openSubModal(
    '修改主密码',
    `<label>当前主密码<input id="vault-cur-pw" type="password" placeholder="输入当前主密码"></label>` +
    `<label>新主密码（至少 6 位）<input id="vault-new-pw" type="password" placeholder="输入新主密码"></label>` +
    `<label>确认新主密码<input id="vault-confirm-pw" type="password" placeholder="再次输入新主密码"></label>` +
    `<div id="vault-modal-err" style="color:#f87171;font-size:12px;margin-top:4px" hidden></div>`,
    '保存修改',
    async () => {
      const cur = $('vault-cur-pw')?.value || '';
      const pw1 = $('vault-new-pw')?.value || '';
      const pw2 = $('vault-confirm-pw')?.value || '';
      const errEl = $('vault-modal-err');
      if (pw1.length < 6) {
        if (errEl) { errEl.textContent = '新主密码长度至少需要 6 位'; errEl.hidden = false; }
        return;
      }
      if (pw1 !== pw2) {
        if (errEl) { errEl.textContent = '两次输入的新主密码不一致'; errEl.hidden = false; }
        return;
      }
      try {
        vaultState = await invoke('vault_change_password', { currentPassword: cur, newPassword: pw1 });
        renderVaultUI();
        closeSubModal();
        showToast('主密码已更新，所有凭据已重新加密', 'info');
      } catch (e) {
        if (errEl) { errEl.textContent = String(e); errEl.hidden = false; }
      }
    }
  );
  setTimeout(() => $('vault-cur-pw')?.focus(), 50);
});

$('btn-vault-disable')?.addEventListener('click', () => {
  openSubModal(
    '关闭主密码加密',
    `<div style="font-size:12px;color:#fbbf24;margin-bottom:10px">关闭后，本地保存的 SSH 凭据将恢复为明文存储在 SQLite 中。</div>` +
    `<label>当前主密码<input id="vault-cur-pw" type="password" placeholder="输入当前主密码确认"></label>` +
    `<div id="vault-modal-err" style="color:#f87171;font-size:12px;margin-top:4px" hidden></div>`,
    '确认关闭',
    async () => {
      const cur = $('vault-cur-pw')?.value || '';
      const errEl = $('vault-modal-err');
      try {
        vaultState = await invoke('vault_disable', { currentPassword: cur });
        renderVaultUI();
        closeSubModal();
        showToast('已关闭主密码加密', 'info');
      } catch (e) {
        if (errEl) { errEl.textContent = String(e); errEl.hidden = false; }
      }
    }
  );
  setTimeout(() => $('vault-cur-pw')?.focus(), 50);
});

/* ================= 版本管理与 GitHub 更新检查 ================= */
let appVersionMeta = { version: '0.3.0', repo: 'Eilens/termix', releases_url: 'https://github.com/Eilens/termix/releases' };
let latestUpdateResult = null;
let updateCheckInFlight = false;

function syncUpdateSettingsUI(statusMsg) {
  const verEl = $('upd-cur-version');
  if (verEl) {
    const archTag = runtimePlatform.arch ? ` · ${runtimePlatform.arch}` : '';
    verEl.textContent = `v${appVersionMeta.version}${archTag}`;
  }
  const autoEl = $('set-auto-update');
  if (autoEl) autoEl.checked = appSettings.autoCheckUpdate !== false;
  const stEl = $('upd-status-text');
  if (stEl && statusMsg != null) stEl.textContent = statusMsg;
}

function showUpdateBanner(res) {
  latestUpdateResult = res;
  const dot = $('nav-update-dot');
  if (dot) dot.hidden = !res?.has_update;
  const banner = $('update-banner');
  if (!banner) return;
  if (!res?.has_update) {
    banner.hidden = true;
    return;
  }
  const textEl = $('ub-text');
  if (textEl) {
    textEl.textContent = `发现新版本 v${res.latest_version}（当前 v${res.current_version}）`;
  }
  banner.hidden = false;
}

function openUpdateModal(res) {
  if (!res) return;
  const dateStr = res.published_at ? String(res.published_at).slice(0, 10) : '';
  const notes = (res.release_notes || '').trim() || '暂无更新说明，可前往 GitHub Releases 查看详情。';
  const assetTip = res.asset_name ? `<span class="pill ok">${escapeHtml(res.asset_name)}</span>` : '';
  const html =
    `<div class="upd-modal-meta">` +
    `<span class="pill">当前 v${escapeHtml(res.current_version)}</span>` +
    `<span>→</span>` +
    `<span class="pill info">最新 v${escapeHtml(res.latest_version || '')}</span>` +
    (dateStr ? `<span>${escapeHtml(dateStr)}</span>` : '') +
    assetTip +
    `</div>` +
    `<div class="upd-notes">${escapeHtml(notes)}</div>` +
    `<div class="upd-links">` +
    `<button id="upd-open-page-link" class="btn-tool" type="button">打开 GitHub Releases 页面</button>` +
    `</div>`;
  openSubModal(res.release_name || `Termix v${res.latest_version}`, html, '前往下载', async () => {
    try {
      await invoke('open_external_url', { url: res.download_url || res.html_url });
      showToast('已在浏览器中打开下载链接', 'info');
    } catch (e) {
      showToast(String(e));
    }
    closeSubModal();
  });
  setTimeout(() => {
    $('upd-open-page-link')?.addEventListener('click', () => {
      invoke('open_external_url', { url: res.html_url || appVersionMeta.releases_url }).catch(() => {});
    });
  }, 0);
}

async function runUpdateCheck({ silent = false } = {}) {
  if (updateCheckInFlight) return;
  updateCheckInFlight = true;
  const btn = $('btn-check-update');
  if (btn) {
    btn.disabled = true;
    btn.textContent = window.t('upd.checking');
  }
  try {
    const res = await invoke('check_for_updates');
    if (res.current_version) appVersionMeta.version = res.current_version;
    if (res.error) {
      syncUpdateSettingsUI(`检查失败：${res.error}`);
      if (!silent) showToast(res.error);
      return;
    }
    if (res.no_release) {
      syncUpdateSettingsUI(`当前 v${res.current_version}（GitHub 暂未发布正式 Release）`);
      showUpdateBanner({ has_update: false });
      if (!silent) showToast('GitHub 暂未发布正式 Release', 'info');
      return;
    }
    if (res.has_update) {
      syncUpdateSettingsUI(`发现新版本 v${res.latest_version}（当前 v${res.current_version}）`);
      const skipped = silent && appSettings.ignoredVersion && appSettings.ignoredVersion === res.latest_version;
      if (skipped) {
        const dot = $('nav-update-dot');
        if (dot) dot.hidden = false;
        latestUpdateResult = res;
      } else {
        showUpdateBanner(res);
      }
      if (!silent) openUpdateModal(res);
    } else {
      syncUpdateSettingsUI(`已是最新版本 v${res.current_version}`);
      showUpdateBanner({ has_update: false });
      if (!silent) showToast(`当前已是最新版本 v${res.current_version}`, 'info');
    }
  } catch (err) {
    const msg = String(err);
    syncUpdateSettingsUI(`检查失败：${msg}`);
    if (!silent) showToast(`检查更新失败: ${msg}`);
  } finally {
    updateCheckInFlight = false;
    if (btn) {
      btn.disabled = false;
      btn.textContent = window.t('upd.check_now');
    }
  }
}

$('ub-view-btn')?.addEventListener('click', () => openUpdateModal(latestUpdateResult));
$('ub-skip-btn')?.addEventListener('click', () => {
  if (latestUpdateResult?.latest_version) {
    appSettings.ignoredVersion = latestUpdateResult.latest_version;
    saveSetting('ignoredVersion', appSettings.ignoredVersion);
    showToast(`已忽略 v${appSettings.ignoredVersion}，有更高版本时仍会提醒`, 'info');
  }
  if ($('update-banner')) $('update-banner').hidden = true;
});
$('ub-close-btn')?.addEventListener('click', () => {
  if ($('update-banner')) $('update-banner').hidden = true;
});
$('btn-check-update')?.addEventListener('click', () => runUpdateCheck({ silent: false }));
$('btn-open-releases')?.addEventListener('click', () => {
  invoke('open_external_url', { url: appVersionMeta.releases_url }).catch(e => showToast(String(e)));
});
$('set-auto-update')?.addEventListener('change', e => {
  appSettings.autoCheckUpdate = e.target.checked;
  saveSetting('autoCheckUpdate', String(appSettings.autoCheckUpdate));
});

/* ================= 初始化 ================= */
loadSettings().then(async () => {
  await refreshVaultStatus();
  try {
    const v = await invoke('app_version_info');
    if (v?.version) appVersionMeta = { ...appVersionMeta, ...v };
  } catch (e) {}
  syncUpdateSettingsUI();
  syncHighlightUI();
  renderWorkspaceTemplatesSection();
  refreshHosts();
  if (vaultState.enabled && !vaultState.unlocked) {
    openVaultUnlockModal();
  }
  // 后台静默检查 GitHub Releases 新版本
  if (appSettings.autoCheckUpdate !== false) {
    setTimeout(() => runUpdateCheck({ silent: true }), 2500);
  }
  try {
    const launch = await invoke('bastion_pending_info');
    if (launch && launch.host) {
      const modeTip = launch.interactive_only ? '（仅交互模式）' : '';
      showToast(`堡垒机拉起 ${launch.label}${modeTip}`, 'info');
      await establishConnect(
        connId => invoke('bastion_connect_pending', { connId }),
        launch.label,
        { kind: 'bastion', interactiveOnly: !!launch.interactive_only },
        {
          subtitle: `SSH ${launch.username ? `${launch.username}@` : ''}${launch.host}:${launch.port || 22}${launch.interactive_only ? ' · interactive-only' : ''}`,
          icon: pickHostIcon({ label: launch.label, hostname: launch.host }),
          retryFn: null,
        }
      );
      return;
    }
  } catch (err) {
    showToast(`堡垒机自动连接失败: ${err}`);
  }
  switchView('hosts');
  setStatus('未连接');
});
