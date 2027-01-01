const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { Terminal } = require('../src/vendor/xterm.min.js');
const main = fs.readFileSync(require.resolve('../src/main.js'), 'utf8');

function fixture() {
  const elements = new Map();
  function element() {
    const children = new Map();
    return {
      rows: [], style: {}, selectedOptions: [{ textContent: 'test' }],
      classList: { contains: () => true, toggle() {}, add() {}, remove() {} },
      set innerHTML(value) { this.rows = []; this.html = value; },
      get innerHTML() { return this.html ?? this.textContent; },
      addEventListener(type, fn) { this[type] = fn; },
      setAttribute() {},
      appendChild(row) { this.rows.push(row); },
      querySelector(key) {
        if (!children.has(key)) children.set(key, element());
        return children.get(key);
      },
    };
  }
  function $(key) {
    if (!elements.has(key)) elements.set(key, element());
    return elements.get(key);
  }
  const pending = [];
  function invoke(cmd, args) {
    return new Promise((resolve, reject) => pending.push({ cmd, args, resolve, reject }));
  }
  const frames = [];
  const ctx = vm.createContext({
    document: { getElementById: $, createElement: element, querySelectorAll: () => [], addEventListener() {} },
    window: { __TAURI__: { core: { invoke }, event: { listen() {} } }, addEventListener() {} },
    requestAnimationFrame(fn) { frames.push(fn); return frames.length; },
    cancelAnimationFrame() {}, setInterval: () => 1, clearInterval() {}, setTimeout: () => 1, clearTimeout() {},
    TextEncoder, btoa, console, navigator: { platform: 'Win32' },
  });
  vm.runInContext(main.slice(0, main.indexOf('loadSettings().then(')), ctx);
  const run = code => vm.runInContext(code, ctx);
  run('showToast = () => {};');
  return { ctx, $, pending, run, render() { frames.splice(0).forEach(fn => fn()); } };
}

test('late SFTP listings and stale delete confirmations cannot cross hosts', async () => {
  const { ctx, $, pending, run } = fixture();
  $('sftp-host-select').value = '1';
  const a = ctx.sftpLoadDir('/A');
  $('sftp-host-select').value = '2';
  const b = ctx.sftpLoadDir('/B');
  pending[1].resolve({ entries: [{ name: 'report ' }] });
  await b;
  pending[0].resolve({ entries: [{ name: 'old' }] });
  await a;
  assert.equal($('sftp-path').value, '/B');
  assert.equal($('sftp-tbody').rows.length, 1);
  const remove = $('sftp-tbody').rows[0].querySelector('.act-rm').click;
  run('showConfirm = async () => true');
  const deleting = remove();
  $('sftp-host-select').value = '1';
  await deleting;
  assert.equal(pending.length, 2);
  $('sftp-host-select').value = '2';
  const valid = remove();
  await new Promise(setImmediate);
  assert.equal(pending[2].cmd, 'sftp_remove');
  assert.equal(pending[2].args.path, '/B/report ');
  assert.equal(pending[2].args.hostId, 2);
  pending[2].resolve();
  await valid;
});

test('cancelled overwrite and directory change while reading prevent upload', async () => {
  const { ctx, $, pending, run } = fixture();
  $('sftp-host-select').value = '1';
  const load = ctx.sftpLoadDir('/');
  pending[0].resolve({ entries: [{ name: 'report' }] });
  await load;
  run('showConfirm = async () => false');
  const file = { name: 'report', size: 1, arrayBuffer: async () => new ArrayBuffer(1) };
  await ctx.sftpUploadBrowserFiles([file]);
  assert.equal(pending[1].cmd, 'sftp_list');
  pending[1].resolve({ entries: [] });
  await new Promise(setImmediate);
  const upload = ctx.sftpUploadBrowserFiles([file]);
  ctx.invalidateSftp();
  await upload;
  assert.equal(pending.length, 2);
});

test('quick connect and reconnect both carry the chosen jump host', async () => {
  const { ctx, $, pending, run } = fixture();
  ctx.document.querySelector = () => ({ value: 'password' });
  for (const key of ['label', 'group', 'host', 'username', 'password', 'port']) {
    $('f-' + key).value = key;
  }
  $('f-jump-host').value = '7';
  run(`clearModalError = () => {};
    pickHostIcon = () => '';
    establishConnect = async (factory, name, meta) => {
      sessions.set('quick', { name, meta });
      factory('test');
    };`);
  await ctx.doModalConnect();
  await ctx.duplicateSession('quick');
  assert.deepEqual(pending.map(p => [p.cmd, p.args.jumpHostId]), [['ssh_connect', 7], ['ssh_connect', 7]]);
});

test('HTML file drop uploads to the confirmed directory with overwrite consent', async () => {
  const config = require('../src-tauri/tauri.conf.json');
  assert.equal(config.app.windows.find(w => w.label === 'main').dragDropEnabled, false);
  const { ctx, $, pending, run } = fixture();
  $('sftp-host-select').value = '3';
  const load = ctx.sftpLoadDir('/test ');
  pending[0].resolve({ entries: [{ name: 'file' }] });
  await load;
  run('showConfirm = async () => true');
  const file = { name: 'file', size: 1, arrayBuffer: async () => Uint8Array.of(255).buffer };
  const drop = $('sftp-drop-zone').drop({ preventDefault() {}, dataTransfer: { files: [file] } });
  await new Promise(setImmediate);
  assert.equal(pending[1].cmd, 'sftp_upload');
  assert.deepEqual({ ...pending[1].args }, {
    hostId: 3, remoteDir: '/test ', filename: 'file', dataB64: '/w==', overwrite: true,
  });
  pending[1].resolve();
  await drop;
});

test('disconnected or closing source cannot broadcast to another host', () => {
  const { ctx, run, pending } = fixture();
  run("broadcastEnabled = true; sessions.set('a', {disconnected:true}); sessions.set('b', {});");
  ctx.sendTerminalInput('a', 'test');
  run("sessions.set('a', {manualClose:true})");
  ctx.sendTerminalInput('a', 'test');
  assert.equal(pending.length, 0);
  ctx.sendTerminalInput('b', 'test');
  assert.deepEqual(pending.map(p => p.args.id), ['b']);
});

test('late monitor sample cannot overwrite current session or reset its baseline', async () => {
  const { $, pending, run } = fixture();
  run("monitorEnabled = true; for (const id of ['a','b']) sessions.set(id, {meta:{kind:'saved',host:{id}}}); activeSessionId='a'; syncMonitorUI()");
  run("activeSessionId='b'; syncMonitorUI()");
  assert.deepEqual(pending.map(p => p.args.sessionId), ['a','b']);
  pending[1].resolve({ load: 'B', disk_pct: 20 });
  pending[0].resolve({ load: 'A', disk_pct: 80 });
  await new Promise(setImmediate);
  assert.equal($('mon-load-val').textContent, 'B');
  assert.equal(run('monitorPrevSample.load'), 'B');
  run("sessions.get('b').disconnected=true; syncMonitorUI()");
  assert.equal(run('monitorRun'), null);
  assert.equal($('mon-load-val').textContent, '--');
});

test('xterm decorations preserve split UTF-8, OSC and SGR output', async () => {
  const { ctx, run, render } = fixture();
  const term = new Terminal({ allowProposedApi: true });
  const decorations = [];
  const register = term.registerDecoration.bind(term);
  term.registerDecoration = opts => { decorations.push(opts); return register(opts); };
  run('highlightEnabled=true');
  const layer = ctx.installHighlights(term);
  const data = Buffer.from('\x1b]0;ERROR\x07中文 ERROR \x1b[34mWARN rest\x1b[0m');
  for (const byte of data) await new Promise(resolve => term.write(Uint8Array.of(byte), resolve));
  layer.schedule();
  render();
  const line = term.buffer.active.getLine(0);
  assert.equal(line.translateToString(true), '中文 ERROR WARN rest');
  assert.equal(line.getCell(16).getFgColor(), 4);
  assert.deepEqual(decorations.map(d => [d.x, d.width]), [[5, 5]]);
  run('highlightEnabled=false');
  layer.schedule();
  render();
  assert.ok(decorations[0].marker.isDisposed);
  layer.dispose();
  term.dispose();
});

test('getDropZone detects top/bottom even near left tab edge on wide screens', () => {
  const { ctx } = fixture();
  const rect = { left: 0, top: 36, width: 2000, height: 640 };
  assert.equal(ctx.getDropZone(rect, 200, 120), 'top');
  assert.equal(ctx.getDropZone(rect, 200, 600), 'bottom');
  assert.equal(ctx.getDropZone(rect, 200, 350), 'left');
  assert.equal(ctx.getDropZone(rect, 1800, 350), 'right');
});

test('exitSplit keeps all sessions alive and restores standalone tabs', () => {
  const { $, ctx, run } = fixture();
  const removed = [];
  $('workspace-tab').remove = () => removed.push('workspace-tab');
  const mk = () => {
    const tabCls = new Set(['in-workspace']);
    return {
      holder: { classList: { toggle() {}, add() {}, remove() {}, contains: () => false }, querySelector: () => null },
      tabEl: { classList: { toggle() {}, add: c => tabCls.add(c), remove: c => tabCls.delete(c), contains: c => tabCls.has(c) } },
      fit: { fit() {} },
      term: { focus() {} },
      name: 'host',
    };
  };
  ctx.__mk = mk;
  run("sessions.set('a', __mk()); sessions.set('b', __mk()); paneIds = ['a', 'b']; activeSessionId = 'b';");
  ctx.exitSplit();
  assert.deepEqual([...run('paneIds')], ['b']);
  assert.equal(run('activeSessionId'), 'b');
  assert.equal(run('sessions.size'), 2);
  assert.deepEqual(removed, ['workspace-tab']);
  assert.equal(run("sessions.get('a').tabEl.classList.contains('in-workspace')"), false);
  assert.equal(run("sessions.get('b').tabEl.classList.contains('in-workspace')"), false);
});

test('3-pane split fills empty space with right or bottom full span', () => {
  const { $, ctx, run } = fixture();
  const stack = $('term-stack');
  const sCls = new Set();
  stack.classList = {
    add: (...a) => a.forEach(c => sCls.add(c)),
    remove: (...a) => a.forEach(c => sCls.delete(c)),
    toggle: (c, f) => (f ? sCls.add(c) : sCls.delete(c)),
    contains: c => sCls.has(c),
  };
  stack.appendChild = () => {};
  const mk = () => {
    const hCls = new Set();
    const tCls = new Set();
    return {
      holder: {
        classList: {
          add: (...a) => a.forEach(c => hCls.add(c)),
          remove: (...a) => a.forEach(c => hCls.delete(c)),
          toggle: (c, f) => (f ? hCls.add(c) : hCls.delete(c)),
          contains: c => hCls.has(c),
        },
        querySelector: () => null,
      },
      tabEl: { classList: { toggle() {}, add: c => tCls.add(c), remove: c => tCls.delete(c), contains: c => tCls.has(c) } },
      fit: { fit() {} },
      term: { focus() {} },
      name: 'host',
    };
  };
  ctx.__mk = mk;
  $('workspace-tab').remove = () => {};
  run("sessions.set('s2', __mk()); sessions.set('s3', __mk()); sessions.set('s1', __mk()); paneIds = ['s2', 's3', 's1']; activeSessionId = 's3'; splitDir = 'row'; applySplitLayout();");
  assert.equal(stack.classList.contains('layout-grid-3'), true);
  assert.equal(run("sessions.get('s2').holder.classList.contains('cell-c1r1')"), true);
  assert.equal(run("sessions.get('s3').holder.classList.contains('cell-right-full')"), true);
  assert.equal(run("sessions.get('s1').holder.classList.contains('cell-c1r2')"), true);

  run("splitDir = 'col'; applySplitLayout();");
  assert.equal(run("sessions.get('s2').holder.classList.contains('cell-c1r1')"), true);
  assert.equal(run("sessions.get('s3').holder.classList.contains('cell-c2r1')"), true);
  assert.equal(run("sessions.get('s1').holder.classList.contains('cell-bottom-full')"), true);

  run("paneIds = ['s2', 's3']; applySplitLayout();");
  assert.equal(stack.classList.contains('layout-grid-3'), false);
  assert.equal(run("sessions.get('s3').holder.classList.contains('cell-right-full')"), false);
  assert.equal(run("sessions.get('s3').holder.classList.contains('cell-c2r1')"), false);
});

test('detachFromSplit removes only one pane and keeps remaining panes split', () => {
  const { $, ctx, run } = fixture();
  const stack = $('term-stack');
  stack.appendChild = () => {};
  const mk = name => {
    const hCls = new Set();
    const tCls = new Set(['in-workspace']);
    return {
      name,
      holder: {
        classList: {
          add: (...a) => a.forEach(c => hCls.add(c)),
          remove: (...a) => a.forEach(c => hCls.delete(c)),
          toggle: (c, f) => (f ? hCls.add(c) : hCls.delete(c)),
          contains: c => hCls.has(c),
        },
        querySelector: () => null,
      },
      tabEl: {
        classList: {
          toggle: (c, f) => (f ? tCls.add(c) : tCls.delete(c)),
          add: c => tCls.add(c),
          remove: c => tCls.delete(c),
          contains: c => tCls.has(c),
        },
      },
      fit: { fit() {} },
      term: { focus() {} },
    };
  };
  ctx.__mk = mk;
  $('workspace-tab').remove = () => {};
  run("sessions.set('a', __mk('A')); sessions.set('b', __mk('B')); sessions.set('c', __mk('C')); paneIds = ['a', 'b', 'c']; activeSessionId = 'b';");
  assert.equal(ctx.detachFromSplit('b'), true);
  assert.deepEqual([...run('paneIds')], ['a', 'c']);
  assert.equal(run('activeSessionId'), 'a');
  assert.equal(run('sessions.size'), 3);
  assert.equal(run("sessions.get('b').tabEl.classList.contains('in-workspace')"), false);
  assert.equal(run("sessions.get('a').tabEl.classList.contains('in-workspace')"), true);
});

test('duplicate session names auto-number with (1), (2) and rename cleanly', () => {
  const { ctx, run } = fixture();
  assert.equal(ctx.nextUniqueSessionName('82.156.77.35'), '82.156.77.35');
  run(`
    function mkSess(name) {
      const nameEl = { textContent: name };
      const badgeEl = { textContent: name };
      return {
        name,
        tabEl: { title: '', querySelector: s => (s === '.tab-name' ? nameEl : null) },
        holder: { querySelector: s => (s === '.pane-badge-name' ? badgeEl : null) },
      };
    }
    sessions.set('s1', mkSess('82.156.77.35'));
  `);
  assert.equal(ctx.nextUniqueSessionName('82.156.77.35'), '82.156.77.35 (1)');
  run("sessions.set('s2', mkSess('82.156.77.35 (1)'));");
  assert.equal(ctx.nextUniqueSessionName('82.156.77.35'), '82.156.77.35 (2)');
  run("sessions.set('s3', mkSess('节点 (2)'));");
  assert.equal(ctx.nextUniqueSessionName('节点 (2)'), '节点 (2) (1)');
  run("sessions.delete('s2');");
  assert.equal(ctx.nextUniqueSessionName('82.156.77.35'), '82.156.77.35 (1)');
  assert.equal(ctx.renameSession('s1', '生产网关'), true);
  assert.equal(run("sessions.get('s1').name"), '生产网关');
  assert.equal(run("sessions.get('s1').tabEl.querySelector('.tab-name').textContent"), '生产网关');
  assert.equal(run("sessions.get('s1').holder.querySelector('.pane-badge-name').textContent"), '生产网关');
  assert.equal(ctx.nextUniqueSessionName('82.156.77.35'), '82.156.77.35');
});

test('inline tab rename reattaches tab-name before updating text', () => {
  const { ctx, run } = fixture();
  run(`
    const nameEl = { textContent: '82.156.77.35 (1)' };
    const badgeEl = { textContent: '82.156.77.35 (1)' };
    let child = nameEl;
    let madeInput = null;
    const origCreate = document.createElement;
    document.createElement = tag => {
      if (tag !== 'input') return origCreate(tag);
      const handlers = {};
      madeInput = {
        value: '',
        addEventListener(t, fn) { handlers[t] = fn; },
        replaceWith(next) { child = next; },
        focus() {},
        select() {},
        trigger(t, ev) { handlers[t]?.(ev); },
      };
      return madeInput;
    };
    nameEl.replaceWith = next => { child = next; };
    const tabEl = {
      title: '',
      classList: { contains: () => false },
      querySelector: s => (s === '.tab-name' && child === nameEl ? nameEl : s === '.tab-rename-input' && child === madeInput ? madeInput : null),
    };
    sessions.set('s2', {
      name: '82.156.77.35 (1)',
      tabEl,
      holder: { querySelector: s => (s === '.pane-badge-name' ? badgeEl : null) },
    });
    startInlineRenameSession('s2');
    madeInput.value = '111111222';
    madeInput.trigger('keydown', { key: 'Enter', preventDefault() {}, stopPropagation() {} });
    globalThis.__renamed = {
      sessName: sessions.get('s2').name,
      tabText: child.textContent,
      badgeText: badgeEl.textContent,
    };
  `);
  assert.deepEqual({ ...run('globalThis.__renamed') }, {
    sessName: '111111222',
    tabText: '111111222',
    badgeText: '111111222',
  });
});

test('getLatestHost returns updated host record and blocks deleted host duplicate', async () => {
  const { ctx, run } = fixture();
  run("allHosts = [{ id: 7, hostname: 'new.example', port: 2222, username: 'ops', auth_type: 'key' }];");
  assert.equal(ctx.getLatestHost(7).port, 2222);
  assert.equal(ctx.getLatestHost(99), null);
  run("sessions.set('del', { name: 'Old', meta: { kind: 'saved', host: { id: 99, hostname: 'gone' } } });");
  const dup = await ctx.duplicateSession('del');
  assert.equal(dup, null);
});

test('pendingConnects isolates concurrent connects and unlocks host on cancel', () => {
  const { ctx, run } = fixture();
  run(`
    const t1 = { classList: { remove() {}, add() {}, contains: () => false }, remove() {} };
    const t2 = { classList: { remove() {}, add() {}, contains: () => false }, remove() {} };
    pendingConnects.set('c1', { connId: 'c1', displayName: 'WebA', state: 'connecting', cancelled: false, tabEl: t1, hostId: 1 });
    pendingConnects.set('c2', { connId: 'c2', displayName: 'WebA (1)', state: 'connecting', cancelled: false, tabEl: t2, hostId: 2 });
  `);
  assert.equal(ctx.nextUniqueSessionName('WebA'), 'WebA (2)');
  run("connectingHosts.set(1, { connId: 'c1' });");
  run("const e1 = pendingConnects.get('c1'); e1.cancelled = true; if (connectingHosts.get(e1.hostId)?.connId === 'c1') connectingHosts.delete(e1.hostId); removePendingEntry('c1');");
  assert.equal(run('connectingHosts.has(1)'), false);
  assert.equal(run('pendingConnects.has("c2")'), true);
});

test('quick session with cleared password cannot duplicate after vault lock', async () => {
  const { ctx, run } = fixture();
  run("sessions.set('q1', { name: 'Quick', meta: { kind: 'quick', host: '10.0.0.9', port: 22, username: 'root', auth: { type: 'password', password: '' } } });");
  assert.equal(await ctx.duplicateSession('q1'), null);
});

test('multiple workspaces stay isolated when switching to standalone tabs and back', () => {
  const { $, ctx, run } = fixture();
  const stack = $('term-stack');
  const sCls = new Set();
  stack.classList = {
    add: (...a) => a.forEach(c => sCls.add(c)),
    remove: (...a) => a.forEach(c => sCls.delete(c)),
    toggle: (c, f) => (f ? sCls.add(c) : sCls.delete(c)),
    contains: c => sCls.has(c),
  };
  stack.appendChild = () => {};
  const mk = name => {
    const hCls = new Set();
    const tCls = new Set();
    return {
      name,
      holder: {
        classList: {
          add: (...a) => a.forEach(c => hCls.add(c)),
          remove: (...a) => a.forEach(c => hCls.delete(c)),
          toggle: (c, f) => (f ? hCls.add(c) : hCls.delete(c)),
          contains: c => hCls.has(c),
        },
        querySelector: () => null,
      },
      tabEl: {
        classList: {
          toggle: (c, f) => (f ? tCls.add(c) : tCls.delete(c)),
          add: c => tCls.add(c),
          remove: c => tCls.delete(c),
          contains: c => tCls.has(c),
        },
      },
      fit: { fit() {} },
      term: { focus() {} },
    };
  };
  ctx.__mk = mk;
  $('workspace-tab').remove = () => {};
  run(`
    for (const id of ['a', 'b', 'c', 'd', 'e']) sessions.set(id, __mk(id));
    paneIds = ['a', 'b']; activeSessionId = 'a'; workspaceName = 'Prod'; splitDir = 'row'; colRatio = 0.65;
    applySplitLayout();
    globalThis.__ws1 = activeWorkspaceId;
    workspaces.push({ id: 'ws-test', name: 'Test', paneIds: ['c', 'd'], splitDir: 'col', colRatio: 0.5, rowRatio: 0.35, maximizedId: null });
    activateSession('e');
  `);
  assert.equal(run('activeWorkspaceId'), null);
  assert.deepEqual([...run('paneIds')], ['e']);
  assert.equal(run('workspaces.length'), 2);
  assert.equal(run("sessions.get('a').tabEl.classList.contains('in-workspace')"), true);
  assert.equal(run("sessions.get('e').tabEl.classList.contains('in-workspace')"), false);

  run("activateWorkspace('ws-test');");
  assert.equal(run('workspaceName'), 'Test');
  assert.equal(run('splitDir'), 'col');
  assert.equal(run('rowRatio'), 0.35);
  assert.deepEqual([...run('paneIds')], ['c', 'd']);

  run("activateWorkspace(globalThis.__ws1);");
  assert.equal(run('workspaceName'), 'Prod');
  assert.equal(run('splitDir'), 'row');
  assert.equal(run('colRatio'), 0.65);
  assert.deepEqual([...run('paneIds')], ['a', 'b']);

  // Dissolving one workspace does not disturb the other
  run("exitSplit(null, 'ws-test');");
  assert.equal(run('workspaces.length'), 1);
  assert.deepEqual([...run('paneIds')], ['a', 'b']);
});

test('pane maximize toggles cleanly and split ratios apply and reset', () => {
  const { $, ctx, run } = fixture();
  const stack = $('term-stack');
  const sCls = new Set();
  stack.classList = {
    add: (...a) => a.forEach(c => sCls.add(c)),
    remove: (...a) => a.forEach(c => sCls.delete(c)),
    toggle: (c, f) => (f ? sCls.add(c) : sCls.delete(c)),
    contains: c => sCls.has(c),
  };
  stack.appendChild = () => {};
  const mk = name => {
    const hCls = new Set();
    const maxBtn = { textContent: '', title: '' };
    return {
      name,
      holder: {
        classList: {
          add: (...a) => a.forEach(c => hCls.add(c)),
          remove: (...a) => a.forEach(c => hCls.delete(c)),
          toggle: (c, f) => (f ? hCls.add(c) : hCls.delete(c)),
          contains: c => hCls.has(c),
        },
        querySelector: s => (s === '.pane-badge-max' ? maxBtn : null),
      },
      tabEl: { classList: { toggle() {}, add() {}, remove() {}, contains: () => false } },
      fit: { fit() {} },
      term: { focus() {} },
    };
  };
  ctx.__mk = mk;
  $('workspace-tab').remove = () => {};
  run("sessions.set('a', __mk('A')); sessions.set('b', __mk('B')); paneIds = ['a', 'b']; activeSessionId = 'a'; splitDir = 'row'; colRatio = 0.7; applySplitLayout();");
  assert.equal(stack.style.gridTemplateColumns, 'minmax(120px, 0.7fr) minmax(120px, 0.3fr)');
  assert.equal(ctx.clampSplitRatio(0.01), 0.18);
  assert.equal(ctx.clampSplitRatio(0.99), 0.82);

  assert.equal(ctx.toggleMaximizePane('b'), true);
  assert.equal(stack.classList.contains('has-maximized'), true);
  assert.equal(run("sessions.get('b').holder.classList.contains('maximized')"), true);
  assert.equal(run("sessions.get('b').holder.querySelector('.pane-badge-max').textContent"), '⤡');
  assert.equal(stack.style.gridTemplateColumns, '');

  assert.equal(ctx.toggleMaximizePane('b'), false);
  assert.equal(stack.classList.contains('has-maximized'), false);
  assert.equal(stack.style.gridTemplateColumns, 'minmax(120px, 0.7fr) minmax(120px, 0.3fr)');

  ctx.resetSplitRatios();
  assert.equal(run('colRatio'), 0.5);
  assert.equal(run('rowRatio'), 0.5);
  assert.equal(stack.style.gridTemplateColumns, 'minmax(120px, 0.5fr) minmax(120px, 0.5fr)');
});

test('workspace templates serialize without plaintext passwords and save/delete cleanly', () => {
  const { ctx, pending, run } = fixture();
  run(`
    sessions.set('s1', { name: 'Web', meta: { kind: 'saved', host: { id: 10 } } });
    sessions.set('s2', { name: 'Local', meta: { kind: 'local', shell: 'powershell' } });
    sessions.set('s3', { name: 'Quick', meta: { kind: 'quick', host: '10.0.0.1', auth: { type: 'password', password: 'SECRET' } } });
    paneIds = ['s1', 's2', 's3'];
    splitDir = 'col';
    colRatio = 0.6;
    rowRatio = 0.4;
  `);
  const tpl = ctx.saveWorkspaceTemplate('DevStack');
  assert.ok(tpl);
  assert.equal(tpl.panes.length, 2);
  assert.equal(JSON.stringify(tpl).includes('SECRET'), false);
  assert.deepEqual(JSON.parse(JSON.stringify(tpl.panes)), [
    { kind: 'saved', hostId: 10, label: 'Web' },
    { kind: 'local', shell: 'powershell', label: 'Local' },
  ]);
  const saveCall = pending.find(p => p.cmd === 'settings_set' && p.args.key === 'workspaceTemplates');
  assert.ok(saveCall);
  ctx.deleteWorkspaceTemplate(tpl.id);
  assert.equal(run('savedWorkspaceTemplates.length'), 0);
});

test('broadcast inside a workspace does not send to another workspace panes', () => {
  const { ctx, pending, run } = fixture();
  run(`
    broadcastEnabled = true;
    for (const id of ['a', 'b', 'c', 'd']) sessions.set(id, { name: id });
    workspaces.push({ id: 'w1', name: 'W1', paneIds: ['a', 'b'], splitDir: 'row', colRatio: 0.5, rowRatio: 0.5, maximizedId: null });
    workspaces.push({ id: 'w2', name: 'W2', paneIds: ['c', 'd'], splitDir: 'row', colRatio: 0.5, rowRatio: 0.5, maximizedId: null });
    activeWorkspaceId = 'w1';
    paneIds = ['a', 'b'];
  `);
  ctx.sendTerminalInput('a', 'ls');
  assert.deepEqual(pending.map(p => p.args.id), ['a', 'b']);
});

test('closedSessionHistory records only saved/local sessions and caps at 10', () => {
  const { ctx, run } = fixture();
  run(`
    recordClosedSession({ name: 'q', meta: { kind: 'quick', auth: { type: 'password', password: 'x' } } });
    recordClosedSession({ name: 'b', meta: { kind: 'bastion' } });
    for (let i = 1; i <= 12; i++) recordClosedSession({ name: 'H' + i, customName: true, meta: { kind: 'saved', host: { id: i } } });
  `);
  assert.equal(run('closedSessionHistory.length'), 10);
  assert.equal(run('closedSessionHistory[0].hostId'), 3);
  assert.equal(run('closedSessionHistory[9].hostId'), 12);
});

test('sidebar SFTP rejects non-saved hosts and ignores late listings across hosts', async () => {
  const { $, ctx, pending, run } = fixture();
  run(`
    allHosts = [
      { id: 1, label: 'Web', hostname: '10.0.0.1', username: 'root', port: 22 },
      { id: 2, label: 'DB', hostname: '10.0.0.2', username: 'root', port: 22 },
    ];
    sessions.set('s1', { name: 'Web', meta: { kind: 'saved', host: allHosts[0] } });
    sessions.set('s2', { name: 'DB', meta: { kind: 'saved', host: allHosts[1] } });
    sessions.set('loc', { name: 'Local', meta: { kind: 'local' } });
    sessions.set('bast', { name: 'Bast', meta: { kind: 'saved', host: allHosts[0], interactiveOnly: true } });
    activeSessionId = 'loc';
  `);
  assert.equal(ctx.getActiveSftpHost(), null);
  run("activeSessionId = 'bast';");
  assert.equal(ctx.getActiveSftpHost(), null);
  run("activeSessionId = 's1';");
  assert.equal(ctx.getActiveSftpHost().id, 1);

  const loadA = ctx.tsSftpLoadDir('/etc');
  run("activeSessionId = 's2';");
  const loadB = ctx.tsSftpLoadDir('/var');
  pending[1].resolve({ path: '/var', entries: [{ name: 'log', is_dir: true, size: 0, perm: 'drwxr-xr-x' }] });
  await loadB;
  pending[0].resolve({ path: '/etc', entries: [{ name: 'passwd', is_dir: false, size: 10, perm: '-rw-r--r--' }] });
  await loadA;
  assert.equal(run('tsSftpDirectory.hostId'), 2);
  assert.equal(run('tsSftpDirectory.path'), '/var');
  assert.equal($('ts-sftp-path').value, '/var');
  assert.deepEqual([...run('tsSftpEntries.map(e => e.name)')], ['log']);
});

test('remote editor tracks dirty state, saves atomically, and guards stale loads', async () => {
  const { $, ctx, pending, run } = fixture();
  // 1. New file saves with overwrite=false, then becomes overwrite=true on second save
  await ctx.openRemoteEditor({ hostId: 7, hostLabel: 'Prod', path: '/etc/demo.conf', isNew: true });
  $('editor-textarea').value = 'port=8080\n';
  $('editor-textarea').input();
  assert.equal(run('editorState.dirty'), true);
  const save1 = ctx.saveRemoteEditor();
  assert.equal(pending[0].cmd, 'sftp_save_text');
  assert.equal(pending[0].args.overwrite, false);
  pending[0].resolve('/etc/demo.conf');
  assert.equal(await save1, true);
  assert.equal(run('editorState.dirty'), false);
  assert.equal(run('editorState.isNew'), false);

  // Confirm closing with unsaved changes
  $('editor-textarea').value = 'port=9090\n';
  $('editor-textarea').input();
  run('showConfirm = async () => false;');
  assert.equal(await ctx.closeRemoteEditor(), false);
  assert.equal(run('editorState.open'), true);

  // Second save overwrites
  const save2 = ctx.saveRemoteEditor();
  assert.equal(pending[1].args.overwrite, true);
  pending[1].resolve('/etc/demo.conf');
  await save2;

  // Stale load after close cannot overwrite closed editor
  const readPromise = ctx.openRemoteEditor({ hostId: 7, hostLabel: 'Prod', path: '/etc/slow.conf' });
  await ctx.closeRemoteEditor(true);
  pending[2].resolve({ path: '/etc/slow.conf', content: 'stale', size: 5, perm: '-rw-r--r--', is_crlf: false });
  assert.equal(await readPromise, false);
  assert.equal(run('editorState.open'), false);
});

test('multi-line paste requires confirmation while single-line pastes directly', async () => {
  const { ctx, pending, run } = fixture();
  run("sessions.set('a', { name: 'A' }); activeSessionId = 'a';");
  let confirms = 0;
  run('showConfirm = async () => { globalThis.__confirms++; return false; }; globalThis.__confirms = 0;');

  // Single-line sends immediately without confirmation
  assert.equal(await ctx.pasteTextToTerminal('a', 'ls -la'), true);
  assert.equal(run('globalThis.__confirms'), 0);
  assert.equal(pending.length, 1);

  // Multi-line blocked when user cancels
  assert.equal(await ctx.pasteTextToTerminal('a', 'echo 1\necho 2'), false);
  assert.equal(run('globalThis.__confirms'), 1);
  assert.equal(pending.length, 1);

  // Multi-line sent when user confirms
  run('showConfirm = async () => { globalThis.__confirms++; return true; };');
  assert.equal(await ctx.pasteTextToTerminal('a', 'echo 1\necho 2'), true);
  assert.equal(run('globalThis.__confirms'), 2);
  assert.equal(pending.length, 2);
});

test('parseOsc7Path decodes valid file URIs and rejects invalid payloads', () => {
  const { ctx } = fixture();
  assert.equal(ctx.parseOsc7Path('file://web01/etc/nginx/'), '/etc/nginx');
  assert.equal(ctx.parseOsc7Path('file:///'), '/');
  assert.equal(ctx.parseOsc7Path('file://host/opt/my%20app'), '/opt/my app');
  assert.equal(ctx.parseOsc7Path('http://example.com/etc'), null);
  assert.equal(ctx.parseOsc7Path('file://host/bad%ZZ'), null);
  assert.equal(ctx.parseOsc7Path('file://host/bad\npath'), null);
});

test('command history filters secrets, deduplicates, sorts favorites, and merges snippets', () => {
  const { ctx, run } = fixture();
  assert.equal(ctx.recordExecutedCommand(' leading-space-cmd', 'Web'), false);
  assert.equal(ctx.recordExecutedCommand('export API_KEY=supersecret', 'Web'), false);
  assert.equal(ctx.recordExecutedCommand('mysql -u root -pSecret123', 'Web'), false);
  assert.equal(ctx.recordExecutedCommand('mysecretpw', 'Web', 'Password: '), false);
  assert.equal(ctx.recordExecutedCommand('docker ps -a', 'Web'), true);
  assert.equal(ctx.recordExecutedCommand('systemctl status nginx', 'Web'), true);
  assert.equal(ctx.recordExecutedCommand('docker ps -a', 'DB'), true);
  assert.equal(run('cmdHistory.length'), 2);
  assert.equal(run('cmdHistory[0].cmd'), 'docker ps -a');
  assert.equal(run('cmdHistory[0].count'), 2);

  run(`
    cmdHistory[1].fav = true;
    cmdHistory.sort((a, b) => (Number(!!b.fav) - Number(!!a.fav)) || ((b.ts || 0) - (a.ts || 0)));
    chSnippetsCache = [{ label: 'Reload Nginx', group_name: 'Ops', command: 'nginx -s reload' }];
  `);
  const items = [...run('buildCmdHistoryItems("nginx")')];
  assert.equal(items.length, 2);
  assert.equal(items[0].cmd, 'systemctl status nginx');
  assert.equal(items[0].fav, true);
  assert.equal(items[1].kind, 'snippet');
});

test('batch execute sends strictly to checked live hosts and confirms multi-line scripts', async () => {
  const { $, ctx, pending, run } = fixture();
  run(`
    sessions.set('a', { name: 'Web1' });
    sessions.set('b', { name: 'Web2' });
    sessions.set('c', { name: 'DB' });
    sessions.set('d', { name: 'Off', disconnected: true });
    batchSelectedIds.add('a');
    batchSelectedIds.add('c');
    batchSelectedIds.add('d');
  `);
  $('batch-cmd-input').value = 'uptime';
  assert.equal(await ctx.executeBatchCommand(true), 2);
  assert.deepEqual(pending.filter(p => p.cmd === 'ssh_write').map(p => p.args.id), ['a', 'c']);

  // Multi-line confirmation blocks when cancelled
  $('batch-cmd-input').value = 'cd /app\nnpm start';
  run('showConfirm = async () => false;');
  assert.equal(await ctx.executeBatchCommand(true), 0);
  run('showConfirm = async () => true;');
  assert.equal(await ctx.executeBatchCommand(true), 2);
});

test('quick palette searches hosts, workspaces, templates, snippets, and actions', () => {
  const { ctx, run } = fixture();
  run(`
    allHosts = [{ id: 1, label: 'Prod-Nginx', hostname: '10.0.0.1', username: 'root', port: 22 }];
    sessions.set('s1', { name: 'Prod-Nginx', meta: { kind: 'saved', host: allHosts[0] } });
    workspaces.push({ id: 'w1', name: 'ProdCluster', paneIds: ['s1', 's2'], splitDir: 'row', colRatio: 0.5, rowRatio: 0.5 });
    savedWorkspaceTemplates.push({ id: 't1', name: 'NginxOps', panes: [{ kind: 'saved', hostId: 1 }] });
    paletteSnippetsCache = [{ label: 'Reload Nginx', command: 'nginx -s reload' }];
  `);
  const items = [...run('buildPaletteItems("nginx")')];
  assert.ok(items.some(i => i.kindLabel === '主机' && i.title === 'Prod-Nginx'));
  assert.ok(items.some(i => i.kindLabel === '模板' && i.title === 'NginxOps'));
  assert.ok(items.some(i => i.kindLabel === 'Snippet' && i.title === 'Reload Nginx'));
});

test('ops panel ignores stale responses and handles missing docker/systemd cleanly', async () => {
  const { $, ctx, pending, run } = fixture();
  run("opsSessionId = 's1';");
  const p1 = ctx.loadOpsKind('procs');
  const p2 = ctx.loadOpsKind('docker');
  pending[1].resolve('__NO_DOCKER__\n');
  await p2;
  pending[0].resolve('PID %CPU COMM\n1 9.0 node\n');
  await p1;
  assert.equal($('ops-output').textContent, '未检测到 Docker CLI。');

  const p3 = ctx.loadOpsKind('services');
  pending[2].resolve('__NO_SYSTEMD__\n');
  await p3;
  assert.equal($('ops-output').textContent, '未检测到 systemctl / systemd。');
});

test('permStrToOctal parses unix modes and findTextOffsets finds matches accurately', () => {
  const { ctx } = fixture();
  assert.equal(ctx.permStrToOctal('-rw-r--r--'), '644');
  assert.equal(ctx.permStrToOctal('drwxr-xr-x'), '755');
  assert.equal(ctx.permStrToOctal('-rw-------'), '600');
  assert.equal(ctx.permStrToOctal(''), '644');

  const ci = ctx.findTextOffsets('Nginx nginx NGINX', 'nginx', false);
  assert.deepEqual(JSON.parse(JSON.stringify(ci)), [
    { start: 0, end: 5 },
    { start: 6, end: 11 },
    { start: 12, end: 17 },
  ]);
  const cs = ctx.findTextOffsets('Nginx nginx NGINX', 'nginx', true);
  assert.deepEqual(JSON.parse(JSON.stringify(cs)), [{ start: 6, end: 11 }]);
});

test('hostMeta persists stars and environment tags and styles active session tabs', () => {
  const { ctx, pending, run } = fixture();
  run(`
    const props = {};
    const tabCls = new Set();
    const tabEl = {
      title: '',
      classList: { toggle: (c, f) => (f ? tabCls.add(c) : tabCls.delete(c)), contains: c => tabCls.has(c) },
      style: { setProperty: (k, v) => { props[k] = v; }, removeProperty: k => { delete props[k]; } },
    };
    globalThis.__props = props;
    sessions.set('s1', { name: 'Prod-1', meta: { kind: 'saved', host: { id: 42 } }, tabEl, holder: { querySelector: () => null } });
    setHostMeta(42, { starred: true, tag: '生产', color: '#ef4444' });
  `);
  assert.equal(run('getHostMeta(42).starred'), true);
  assert.equal(run('getHostMeta(42).tag'), '生产');
  assert.equal(run('globalThis.__props["--env-color"]'), '#ef4444');
  assert.equal(run("sessions.get('s1').tabEl.classList.contains('has-env')"), true);
  assert.ok(pending.some(p => p.cmd === 'settings_set' && p.args.key === 'hostMeta'));

  run('setHostMeta(42, { starred: false, tag: "" });');
  assert.equal(run('Object.keys(getHostMeta(42)).length'), 0);
  assert.equal(run("sessions.get('s1').tabEl.classList.contains('has-env')"), false);
});

test('auto-reconnect schedules capped backoff countdowns and cancels cleanly', () => {
  const { $, ctx, run } = fixture();
  run(`
    sessions.set('s1', { name: 'Prod', disconnected: true, manualClose: false, meta: { kind: 'saved', host: { id: 1 } } });
    sessions.set('b1', { name: 'Bastion', disconnected: true, manualClose: false, meta: { kind: 'bastion' } });
    activeSessionId = 's1';
  `);
  ctx.scheduleAutoReconnect('b1');
  assert.equal(run('autoReconnectState.has("b1")'), false);

  ctx.scheduleAutoReconnect('s1');
  assert.equal(run('autoReconnectState.get("s1").remaining'), 5);
  assert.equal(run('autoReconnectState.get("s1").attempt'), 1);
  assert.match($('reconnect-text').textContent, /5s/);

  ctx.cancelAutoReconnect('s1');
  assert.equal(run('autoReconnectState.has("s1")'), false);
  assert.match($('reconnect-text').textContent, /已保留历史输出/);

  run('sessions.get("s1")._reconnectAttempt = 3;');
  ctx.scheduleAutoReconnect('s1');
  assert.equal(run('autoReconnectState.has("s1")'), false);
});

test('reorderSessionTab updates both Map cycling order and DOM order', () => {
  const { $, ctx, run } = fixture();
  run(`
    const mk = id => ({ name: id, tabEl: { id } });
    sessions.set('a', mk('a'));
    sessions.set('b', mk('b'));
    sessions.set('c', mk('c'));
  `);
  assert.equal(ctx.reorderSessionTab('c', 'a', false), true);
  assert.deepEqual([...run('[...sessions.keys()]')], ['c', 'a', 'b']);
  assert.equal(ctx.reorderSessionTab('c', 'b', true), true);
  assert.deepEqual([...run('[...sessions.keys()]')], ['a', 'b', 'c']);
  assert.equal(ctx.reorderSessionTab('a', 'a', false), false);
});

test('extractSnippetVars and applySnippetVars handle defaults, duplicates, and $ chars safely', () => {
  const { ctx } = fixture();
  const tpl = 'docker logs -f {{container}} --tail {{lines:100}} && echo {{container}}';
  const vars = JSON.parse(JSON.stringify(ctx.extractSnippetVars(tpl)));
  assert.deepEqual(vars, [
    { name: 'container', defaultValue: '' },
    { name: 'lines', defaultValue: '100' },
  ]);
  const out = ctx.applySnippetVars(tpl, { container: 'api-$1', lines: '50' });
  assert.equal(out, 'docker logs -f api-$1 --tail 50 && echo api-$1');
  const withDefault = ctx.applySnippetVars(tpl, { container: 'web' });
  assert.equal(withDefault, 'docker logs -f web --tail 100 && echo web');
});

test('CSV export/import handles Excel BOM, quotes, formula neutralization, and metadata', () => {
  const { ctx, run } = fixture();
  run("hostMeta = { '1': { starred: true, tag: '生产', color: '#ef4444' } };");
  const csv = ctx.buildHostsCsv([
    { id: 1, label: 'Web, "Main"', group_name: 'Prod', hostname: '10.0.0.1', port: 2222, username: 'ops', auth_type: 'key', key_path: '~/.ssh/id_ed25519' },
    { id: 2, label: '=SUM(A1)', group_name: '默认', hostname: '10.0.0.2', port: 22, username: 'root', auth_type: 'password', key_path: null },
  ]);
  assert.equal(csv.startsWith('\uFEFF'), true);
  assert.equal(csv.includes("'=SUM(A1)"), true);
  assert.equal(csv.includes('"Web, ""Main"""'), true);

  const parsed = JSON.parse(JSON.stringify(ctx.parseHostsCsv(csv)));
  assert.equal(parsed.length, 2);
  assert.equal(parsed[0].label, 'Web, "Main"');
  assert.equal(parsed[0].port, 2222);
  assert.equal(parsed[0].starred, true);
  assert.equal(parsed[0].tag, '生产');
  assert.equal(parsed[1].auth_type, 'password');
  assert.deepEqual(JSON.parse(JSON.stringify(ctx.parseHostsCsv('foo,bar\n1,2'))), []);

  const agentParsed = JSON.parse(JSON.stringify(ctx.parseHostsCsv(
    'label,group,hostname,port,username,auth_type,key_path,forward_agent,tmux_session\nAgentBox,Prod,10.0.0.9,22,ops,agent,~/.ssh/ignored,1,prod-main'
  )));
  assert.equal(agentParsed.length, 1);
  assert.equal(agentParsed[0].auth_type, 'agent');
  assert.equal(agentParsed[0].key_path, null);
  assert.equal(agentParsed[0].forward_agent, true);
  assert.equal(agentParsed[0].tmux_session, 'prod-main');
});

test('syncAuthRows toggles agent status row and probes ssh_agent_status', async () => {
  const { $, ctx, pending } = fixture();
  ctx.syncAuthRows('agent');
  assert.equal($('f-password-row').hidden, true);
  assert.equal($('f-key-row').hidden, true);
  assert.equal($('f-agent-row').hidden, false);
  assert.equal(pending[0].cmd, 'ssh_agent_status');
  pending[0].resolve({
    available: true,
    source: 'OpenSSH Agent',
    keys: [{ algorithm: 'ssh-ed25519', comment: 'work@laptop', fingerprint: 'SHA256:abc' }],
    error: null,
  });
  await new Promise(r => setImmediate(r));
  assert.match($('f-agent-status').textContent, /OpenSSH Agent/);
  assert.match($('f-agent-status').textContent, /work@laptop/);

  ctx.syncAuthRows('keyboard_interactive');
  assert.equal($('f-password-row').hidden, true);
  assert.equal($('f-key-row').hidden, true);
  assert.equal($('f-agent-row').hidden, true);
  assert.equal($('f-ki-row').hidden, false);

  ctx.syncAuthRows('password');
  assert.equal($('f-password-row').hidden, false);
  assert.equal($('f-key-row').hidden, true);
  assert.equal($('f-agent-row').hidden, true);
  assert.equal($('f-ki-row').hidden, true);
});

test('handleAuthPromptEvent queues challenges, submits answers, and cancels cleanly', async () => {
  const { $, ctx, pending, run } = fixture();
  ctx.handleAuthPromptEvent({
    request_id: 'ap-1',
    conn_id: 'c1',
    name: '2FA Verification',
    instructions: 'Enter OTP code',
    prompts: [{ prompt: 'Verification code: ', echo: false }],
  });
  ctx.handleAuthPromptEvent({
    request_id: 'ap-2',
    conn_id: 'c1',
    name: 'Second Factor',
    instructions: '',
    prompts: [{ prompt: 'PIN: ', echo: true }],
  });
  assert.equal($('sub-modal-overlay').hidden, false);
  assert.equal($('sub-modal-title').textContent, '2FA Verification');
  $('ki-ans-0').value = '123456';
  await run('subModalOnOk()');
  assert.equal(pending[0].cmd, 'ssh_auth_prompt_respond');
  assert.equal(pending[0].args.requestId, 'ap-1');
  assert.deepEqual(Array.from(pending[0].args.responses), ['123456']);

  // Second prompt should auto-open and cancel sends responses: null
  assert.equal($('sub-modal-title').textContent, 'Second Factor');
  ctx.closeSubModal();
  assert.equal(pending[1].cmd, 'ssh_auth_prompt_respond');
  assert.equal(pending[1].args.requestId, 'ap-2');
  assert.equal(pending[1].args.responses, null);
});

test('isEncryptedBackupText identifies encrypted backup envelopes safely', () => {
  const { ctx } = fixture();
  assert.equal(ctx.isEncryptedBackupText('{"format":"termix-encrypted-backup-v1"}'), true);
  assert.equal(ctx.isEncryptedBackupText('{"app":"Termix","hosts":[]}'), false);
  assert.equal(ctx.isEncryptedBackupText('not json'), false);
});

test('refreshTermLogUI renders usage, default 500 MB cap, and directory path', async () => {
  const { $, ctx, pending } = fixture();
  const p = ctx.refreshTermLogUI();
  assert.equal(pending[0].cmd, 'term_log_status');
  pending[0].resolve({
    dir: 'C:\\Users\\demo\\AppData\\Roaming\\com.termix.app\\logs',
    file_count: 4,
    total_bytes: 12 * 1024 * 1024,
    enabled: true,
    max_mb: 500,
  });
  await p;
  assert.equal($('set-autolog-enabled').checked, true);
  assert.equal($('set-autolog-max-mb').value, '500');
  assert.match($('autolog-status').textContent, /12\.0 MB \/ 500 MB/);
  assert.match($('autolog-status').textContent, /4 个文件/);
});
