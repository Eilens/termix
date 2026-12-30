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
    cancelAnimationFrame() {}, setInterval: () => 1, clearInterval() {},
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
