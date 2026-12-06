'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { registerPanel } = require('../panel');

const tick = () => new Promise(setImmediate);

function setup(handle, source, state = {}) {
  const sent = [];
  const panel = { webview: { html: '', postMessage: m => sent.push(m), onDidReceiveMessage(fn) { this.receive = fn; } },
    onDidDispose(fn) { this.disposeWith = fn; }, reveal() {}, dispose() { this.disposeWith?.(); } };
  const calls = [];
  const vscode = {
    window: { createWebviewPanel: () => panel, showQuickPick: state.quickPick },
    workspace: {
      getWorkspaceFolder: () => ({ uri: { scheme: 'file', fsPath: '/r' }, name: 'r' }),
      asRelativePath: uri => uri.fsPath.replace('/r/', ''),
      findFiles: async () => (state.files || []).map(file => ({ fsPath: '/r/' + file })),
      fs: { readFile: async uri => Buffer.from(state.contents?.[uri.fsPath] || 'x\ny\n') },
    },
    commands: { executeCommand: id => calls.push(id) },
    env: { clipboard: { writeText: async text => calls.push(['copy', text]) } },
    ViewColumn: { Beside: -2 },
    RelativePattern: class {},
  };
  const api = registerPanel(vscode, { subscriptions: [], workspaceState: state.store }, handle,
    state.settings || (async () => {}), () => source, state.describe, state.options);
  api.open();
  return { api, panel, vscode, calls, webview: panel.webview, sent, last: type => sent.filter(m => m.type === type).at(-1) };
}

const editor = { document: { uri: { scheme: 'file', fsPath: '/r/a.js' } } };

test('panel uses a strict CSP with cryptographic nonces and its client script parses', () => {
  const first = setup(async () => {}, editor);
  const second = setup(async () => {}, editor);
  const cspNonce = first.webview.html.match(/script-src 'nonce-([^']+)'/)[1];
  const styleNonce = first.webview.html.match(/<style nonce="([^"]+)">/)[1];
  const scriptMatch = first.webview.html.match(/<script nonce="([^"]+)">([\s\S]*?)<\/script>/);
  assert.equal(styleNonce, cspNonce);
  assert.equal(scriptMatch[1], cspNonce);
  assert.equal(Buffer.from(cspNonce, 'base64').length, 16);
  assert.equal(Buffer.from(cspNonce, 'base64').toString('base64'), cspNonce);
  const secondNonce = second.webview.html.match(/script-src 'nonce-([^']+)'/)[1];
  assert.notEqual(secondNonce, cspNonce);
  new Function(scriptMatch[2]);
  assert.match(first.webview.html, /default-src 'none'/);
  assert.doesNotMatch(first.webview.html, /unsafe-inline|unsafe-eval/);
});

test('streams a reply and restores conversation with history', async () => {
  let turn;
  const { webview, last } = setup(opts => {
    turn = opts;
    opts.onActivity('Reading code');
    opts.onText('A ');
    opts.onText('**b**');
  }, editor);
  webview.receive({ type: 'send', text: 'why?' });
  assert.equal(turn.question, 'why?');
  assert.equal(turn.editor, editor);
  assert.deepEqual(turn.history, []);
  assert.equal(turn.suggestEdit, false);
  await tick();
  assert.ok(last('done'));
  webview.receive({ type: 'ready' });
  assert.deepEqual(last('restore').turns, [{ role: 'user', content: 'why?' }, { role: 'assistant', content: 'A **b**' }]);
  webview.receive({ type: 'send', text: 'and the test?' });
  assert.deepEqual(turn.history, [{ role: 'user', content: 'why?' }, { role: 'assistant', content: 'A **b**' }]);
});

test('a second request is refused while one is running', async () => {
  let turns = 0;
  const { webview, last } = setup(() => { turns += 1; return new Promise(() => {}); }, editor);
  webview.receive({ type: 'send', text: 'one' });
  webview.receive({ type: 'send', text: 'two' });
  assert.equal(turns, 1);
  assert.match(last('note').text, /Stop the current reply first/);
});

test('refuses without a source file and reports failure', async () => {
  const none = setup(async () => assert.fail('ran without source'), undefined);
  none.webview.receive({ type: 'send', text: 'hi' });
  assert.match(none.last('note').text, /trusted local project/);
  const failing = setup(async () => { throw Error('Plasma is unavailable'); }, editor);
  failing.webview.receive({ type: 'send', text: 'hi' });
  await tick();
  assert.deepEqual(failing.last('error'), { type: 'error', text: 'Plasma is unavailable' });
});

test('Stop aborts the running request', async () => {
  let signal;
  const { webview } = setup(opts => { signal = opts.signal; return new Promise(() => {}); }, editor);
  webview.receive({ type: 'send', text: 'hi' });
  webview.receive({ type: 'stop' });
  assert.equal(signal.aborted, true);
});

test('modes select reply guidance and are reported to the view', async () => {
  const turns = [];
  const { webview, last } = setup(opts => { turns.push(opts); }, editor);
  await webview.receive({ type: 'mode', mode: 'edit' });
  assert.equal(last('state').mode, 'edit');
  webview.receive({ type: 'send', text: 'change it' });
  await tick();
  assert.equal(turns[0].suggestEdit, true);
  await webview.receive({ type: 'mode', mode: 'explore' });
  webview.receive({ type: 'send', text: 'trace it' });
  await tick();
  assert.equal(turns[1].suggestEdit, false);
  assert.equal(turns[1].why, true);
  await webview.receive({ type: 'mode', mode: 'bogus' });
  assert.equal(last('state').mode, 'explore');
});

test('retry re-asks the last question without duplicating it', async () => {
  const asked = [];
  const { webview, last, sent } = setup(opts => { asked.push(opts.question); }, editor);
  webview.receive({ type: 'send', text: 'first' });
  await tick();
  webview.receive({ type: 'send', text: 'second' });
  await tick();
  await webview.receive({ type: 'retry' });
  assert.deepEqual(asked, ['first', 'second', 'second']);
  assert.deepEqual(last('restore').turns.map(turn => turn.content), ['first']);
});

test('new conversation clears history and persisted state', async () => {
  const saved = [];
  const store = { get: () => undefined, update: (key, value) => saved.push([key, value]) };
  const { webview, last } = setup(async () => {}, editor, { store });
  webview.receive({ type: 'send', text: 'hello' });
  await tick();
  await webview.receive({ type: 'new' });
  assert.deepEqual(last('restore').turns, []);
  assert.deepEqual(saved.find(([key, value]) => key === 'plasma.turns' && value.length === 0), ['plasma.turns', []]);
});

test('attach adds bounded project context and detach removes it', async () => {
  const seen = [];
  const { webview, last } = setup(opts => { seen.push(opts.attachments); }, editor, {
    files: ['lib/b.js'], contents: { '/r/lib/b.js': 'keep me' }, quickPick: async items => items[0],
  });
  await webview.receive({ type: 'attach' });
  assert.deepEqual(last('state').attached, [{ path: 'lib/b.js', note: '1 lines' }]);
  webview.receive({ type: 'send', text: 'use it' });
  assert.deepEqual(seen[0], [{ path: 'lib/b.js', text: 'keep me' }]);
  await webview.receive({ type: 'detach' });
  assert.deepEqual(last('state').attached, []);
});

test('formatting commands work from the composer', async () => {
  const turns = [];
  const { webview, last } = setup(opts => { turns.push(opts); }, editor);
  webview.receive({ type: 'send', text: '/explore' });
  await tick();
  assert.equal(last('state').mode, 'explore');
  assert.equal(turns.length, 0);
  webview.receive({ type: 'send', text: '/nope' });
  await tick();
  assert.equal(turns.length, 1);
  assert.equal(turns[0].question, '/nope');
});

test('exposes model summary, settings, actions and clipboard', async () => {
  const settingsCalls = [];
  const { webview, calls } = setup(async () => {}, editor, {
    describe: async () => ({ model: 'p/m', effort: 'high' }),
    settings: async () => settingsCalls.push(1),
  });
  webview.receive({ type: 'ready' });
  await tick();
  assert.equal(calls.length, 0);
  await webview.receive({ type: 'settings' });
  assert.equal(settingsCalls.length, 1);
  await webview.receive({ type: 'actions' });
  assert.deepEqual(calls, ['plasma.actions']);
  await webview.receive({ type: 'copy', text: 'reply text' });
  assert.deepEqual(calls.at(-1), ['copy', 'reply text']);
});

test('restores saved conversation and mode', async () => {
  const store = new Map([['plasma.turns', [{ role: 'user', content: 'earlier' }]], ['plasma.mode', 'explore']]);
  const { webview, last } = setup(async () => {}, editor, { store: { get: key => store.get(key), update: async (key, value) => store.set(key, value) } });
  webview.receive({ type: 'ready' });
  assert.deepEqual(last('restore').turns, [{ role: 'user', content: 'earlier' }]);
  assert.equal(last('state').mode, 'explore');
});

test('forwards live thoughts, tool updates with confined locations, plans, usage, compaction, notices and context', async () => {
  const { api, webview, sent, last } = setup(opts => {
    opts.onThought('analyzing');
    opts.onToolUpdate({
      toolCallId: 't1',
      title: 'Read a.js',
      name: 'read',
      kind: 'read',
      status: 'in_progress',
      locations: [{ path: '/r/a.js', line: 7 }, { path: '/outside/secret.txt', line: 1 }],
      hasDiff: true,
    });
    opts.onPlan([{ content: 'Inspect', status: 'in_progress' }]);
    opts.onUsage({ used: 500, size: 10000, cost: { amount: 0.005, currency: 'USD' } });
    opts.onCompaction('in_progress');
    opts.onNotice({ title: 'Heads up', description: 'detail', severity: 'warning' });
    opts.onText('answer');
  }, editor);
  webview.receive({ type: 'send', text: 'check' });
  await tick();
  assert.deepEqual(last('thought'), { type: 'thought', text: 'analyzing' });
  assert.deepEqual(last('tool'), {
    type: 'tool',
    tool: {
      id: 't1',
      title: 'Read a.js',
      name: 'read',
      kind: 'read',
      status: 'in_progress',
      locations: [{ path: 'a.js', line: 7 }],
      hasDiff: true,
    },
  });
  assert.deepEqual(last('plan'), { type: 'plan', entries: [{ content: 'Inspect', status: 'in_progress' }] });
  assert.deepEqual(last('usage'), { type: 'usage', usage: { used: 500, size: 10000, cost: { amount: 0.005, currency: 'USD' } } });
  assert.deepEqual(last('compaction'), { type: 'compaction', status: 'in_progress' });
  assert.deepEqual(last('notice'), { type: 'notice', notice: { title: 'Heads up', description: 'detail', severity: 'warning' } });

  const before = sent.filter(m => m.type === 'context').length;
  api.setContext({ file: 'a.js', startLine: 10, endLine: 18, selected: true });
  api.setContext({ file: 'a.js', startLine: 10, endLine: 18, selected: true });
  const after = sent.filter(m => m.type === 'context');
  assert.equal(after.length, before + 1);
  assert.deepEqual(after.at(-1).context, { file: 'a.js', startLine: 10, endLine: 18, selected: true });
});

test('openFile reveals workspace-confined files and rejects escapes, absolute paths and escaping symlinks', async t => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'plasma-panel-'));
  const realDir = await fs.realpath(dir);
  const root = path.join(realDir, 'work');
  await fs.mkdir(path.join(root, 'src'), { recursive: true });
  const okFile = path.join(root, 'src', 'ok.js');
  const outsideFile = path.join(realDir, 'outside.txt');
  await fs.writeFile(okFile, 'one\ntwo\nthree\n');
  await fs.writeFile(outsideFile, 'secret');
  await fs.symlink(outsideFile, path.join(root, 'escape.js'));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));

  class Position { constructor(line, character) { Object.assign(this, { line, character }); } }
  class Range { constructor(start, end) { Object.assign(this, { start, end }); } }
  class Selection extends Range {}
  const sent = [], opened = [], shown = [], decorations = [];
  const panel = { webview: { html: '', postMessage: m => sent.push(m), onDidReceiveMessage(fn) { this.receive = fn; } },
    onDidDispose(fn) { this.disposeWith = fn; }, reveal() {}, dispose() { this.disposeWith?.(); } };
  const doc = {
    uri: { scheme: 'file', fsPath: okFile },
    lineCount: 3,
    lineAt: i => ({ range: new Range(new Position(i, 0), new Position(i, 5)) }),
  };
  const targetEditor = {
    revealRange(r) { this.revealed = r; },
    setDecorations(mark, ranges) { decorations.push({ mark, ranges }); },
  };
  const folder = { uri: { scheme: 'file', fsPath: root } };
  const source = { document: { uri: { scheme: 'file', fsPath: okFile } } };
  const vscode = {
    Uri: { file: fsPath => ({ scheme: 'file', fsPath }) },
    Position, Range, Selection,
    ThemeColor: class { constructor(id) { this.id = id; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 2 },
    ViewColumn: { Beside: -2 },
    RelativePattern: class {},
    window: {
      createWebviewPanel: () => panel,
      createTextEditorDecorationType: opts => ({ opts, dispose() { this.disposed = true; } }),
      async showTextDocument(d, opts) { shown.push({ d, opts }); return targetEditor; },
    },
    workspace: {
      isTrusted: true,
      workspaceFolders: [folder],
      getWorkspaceFolder: () => folder,
      asRelativePath: uri => path.relative(root, uri.fsPath),
      async openTextDocument(u) { opened.push(u.fsPath); return doc; },
    },
    commands: { executeCommand: () => {} },
    env: { clipboard: { writeText: async () => {} } },
  };
  const api = registerPanel(vscode, { subscriptions: [] }, async () => {}, async () => {}, () => source);
  api.open();

  for (const bad of ['../outside.txt', '/etc/passwd', 'escape.js', 'file:///etc/passwd', 'a\0b']) {
    await panel.webview.receive({ type: 'openFile', path: bad, line: 1 });
  }
  assert.equal(opened.length, 0);
  assert.equal(shown.length, 0);
  assert.equal(sent.filter(m => m.type === 'note' && /outside this project/.test(m.text)).length, 5);

  t.mock.timers.enable({ apis: ['setTimeout'] });
  await panel.webview.receive({ type: 'openFile', path: 'src/ok.js', line: 2, endLine: 3 });
  assert.deepEqual(opened, [okFile]);
  assert.equal(shown.length, 1);
  assert.equal(shown[0].opts.viewColumn, -2);
  assert.deepEqual(targetEditor.selection.start, new Position(1, 0));
  assert.deepEqual(targetEditor.selection.end, new Position(2, 5));
  assert.equal(decorations.length, 1);
  assert.ok(!decorations[0].mark.disposed);

  await panel.webview.receive({ type: 'openFile', path: 'src/ok.js', line: 1, endLine: 1 });
  assert.equal(decorations.length, 2);
  assert.ok(decorations[0].mark.disposed);
  assert.ok(!decorations[1].mark.disposed);

  panel.dispose();
  assert.ok(decorations[1].mark.disposed);
  t.mock.timers.tick(2000);
  assert.equal(decorations.length, 2);
});

test('async onMessage rejections become notes without unhandled promise rejections', async () => {
  const { webview, last } = setup(async () => {}, editor, {
    settings: async () => { throw Error('Settings failed'); },
  });
  await webview.receive({ type: 'settings' });
  assert.deepEqual(last('note'), { type: 'note', text: 'Settings failed' });

  const nonError = setup(async () => {}, editor, {
    settings: async () => { throw 'plain failure'; },
  });
  await nonError.webview.receive({ type: 'settings' });
  assert.deepEqual(nonError.last('note'), { type: 'note', text: 'plain failure' });
});

test('uses options.getContext when provided', async () => {
  const ctx = { file: 'src/app.js', startLine: 4, endLine: 6, selected: true };
  const { webview, last } = setup(async () => {}, editor, {
    options: { getContext: () => ctx },
  });
  await webview.receive({ type: 'ready' });
  assert.deepEqual(last('state').context, ctx);
});

test('registers sidebar WebviewViewProvider when supported and focuses it on open', async () => {
  const registered = [], cmds = [], sent = [];
  let createdPanels = 0, showed = 0;
  const vscode = {
    window: {
      registerWebviewViewProvider(id, provider, opts) {
        registered.push({ id, provider, opts });
        return { dispose() {} };
      },
      createWebviewPanel() { createdPanels += 1; throw Error('unexpected panel'); },
    },
    workspace: {
      getWorkspaceFolder: () => ({ uri: { scheme: 'file', fsPath: '/r' } }),
      asRelativePath: uri => uri.fsPath.replace('/r/', ''),
    },
    commands: { executeCommand: async id => { cmds.push(id); } },
    env: { clipboard: { writeText: async () => {} } },
    ViewColumn: { Beside: -2 },
    RelativePattern: class {},
  };
  const api = registerPanel(vscode, { subscriptions: [] }, async () => {}, async () => {}, () => editor);
  assert.equal(registered.length, 1);
  assert.equal(registered[0].id, 'plasma.chatView');
  assert.equal(registered[0].opts.webviewOptions.retainContextWhenHidden, true);

  api.open();
  await tick();
  assert.deepEqual(cmds, ['plasma.chatView.focus']);
  assert.equal(createdPanels, 0);

  const mockView = {
    webview: { html: '', options: {}, postMessage: m => sent.push(m), onDidReceiveMessage(fn) { this.receive = fn; } },
    show() { showed += 1; },
    onDidDispose() {},
  };
  registered[0].provider.resolveWebviewView(mockView);
  const script = mockView.webview.html.match(/<script nonce="[^"]+">([\s\S]*?)<\/script>/)[1];
  new Function(script);
  assert.match(mockView.webview.html, /default-src 'none'/);
  assert.doesNotMatch(mockView.webview.html, /unsafe-inline|unsafe-eval/);

  api.open();
  assert.equal(showed, 1);
  assert.equal(createdPanels, 0);
  mockView.webview.receive({ type: 'ready' });
  assert.ok(sent.some(m => m.type === 'state'));
});
