'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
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
    state.settings || (async () => {}), () => source, state.describe);
  api.open();
  return { api, vscode, calls, webview: panel.webview, sent, last: type => sent.filter(m => m.type === type).at(-1) };
}

const editor = { document: { uri: { scheme: 'file', fsPath: '/r/a.js' } } };

test('panel uses a strict CSP and its client script parses', () => {
  const { webview } = setup(async () => {}, editor);
  const script = webview.html.match(/<script nonce="[^"]+">([\s\S]*?)<\/script>/)[1];
  new Function(script);
  assert.match(webview.html, /default-src 'none'/);
  assert.doesNotMatch(webview.html, /unsafe-inline|unsafe-eval/);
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
  assert.equal(turn.allowEdit, false);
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

test('modes control editing and are reported to the view', async () => {
  const turns = [];
  const { webview, last } = setup(opts => { turns.push(opts); }, editor);
  await webview.receive({ type: 'mode', mode: 'edit' });
  assert.equal(last('state').mode, 'edit');
  webview.receive({ type: 'send', text: 'change it' });
  await tick();
  assert.equal(turns[0].allowEdit, true);
  await webview.receive({ type: 'mode', mode: 'explore' });
  webview.receive({ type: 'send', text: 'trace it' });
  await tick();
  assert.equal(turns[1].allowEdit, false);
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
