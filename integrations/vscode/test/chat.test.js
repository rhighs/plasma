'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { registerChat } = require('../chat');

const id = 'plasma.pair';
class ChatRequestTurn { constructor(prompt, participant = id, command) { Object.assign(this, { prompt, participant, command }); } }
class ChatResponseMarkdownPart { constructor(text) { this.value = { value: text }; } }
class ChatResponseTurn {
  constructor(root, text, participant = id) {
    Object.assign(this, { participant, result: { metadata: { root } }, response: [new ChatResponseMarkdownPart(text)] });
  }
}
function editor(root, scheme = 'file') { return { document: { uri: { scheme, fsPath: `${root}/file`, root } }, selection: { isEmpty: false } }; }
function fixture(handle = assert.fail, settings = assert.fail) {
  const source = editor('/project'), events = [], registered = {}, ctx = { subscriptions: [] };
  let ask, change, cancel, disposed;
  const participant = { dispose() {} };
  const vscode = {
    ChatRequestTurn, ChatResponseTurn, ChatResponseMarkdownPart,
    workspace: { isTrusted: true, getWorkspaceFolder: uri => uri.root && { uri: { scheme: 'file', fsPath: uri.root } } },
    chat: { createChatParticipant(name, callback) { assert.equal(name, id); ask = callback; return participant; } },
    window: { activeTextEditor: source, visibleTextEditors: [source], onDidChangeActiveTextEditor(fn) { change = fn; return { dispose() {} }; } },
    commands: { registerCommand(name, fn) { registered[name] = fn; return { dispose() {} }; }, executeCommand(...args) { events.push(args); } },
  };
  registerChat(vscode, ctx, handle, settings);
  return { vscode, source, events, participant, registered, focus(e) { vscode.window.activeTextEditor = e; change(e); },
    cancel() { cancel(); }, disposed: () => disposed,
    request({ prompt = 'why here?', command, history = [], cancelled = false } = {}) {
      disposed = false;
      return ask({ prompt, command }, { history }, {
        markdown: value => events.push(['markdown', value]), progress: value => events.push(['progress', value]), button: value => events.push(['button', value]),
      }, { isCancellationRequested: cancelled, onCancellationRequested(fn) { cancel = fn; return { dispose() { disposed = true; } }; } });
    },
  };
}

test('streams markdown and tool progress, using the last project selection after chat takes focus', async () => {
  let turn;
  const f = fixture(async opts => { turn = opts; opts.onText('**one'); opts.onActivity('Reading'); opts.onText(' two**'); });
  const next = editor('/second');
  f.focus(next); f.focus(editor('', 'vscode-chat-code-block')); f.focus(undefined);
  const result = await f.request({ command: 'why', prompt: '' });
  assert.equal(turn.editor, next);
  assert.equal(turn.why, true);
  assert.match(turn.question, /supporting code or test/);
  assert.deepEqual(result, { metadata: { root: '/second' } });
  assert.deepEqual(f.events, [['markdown', '**one'], ['progress', 'Reading'], ['markdown', ' two**']]);
  assert.ok(f.participant.followupProvider.provideFollowups(result).every(item => item.prompt));
  assert.ok(f.participant.followupProvider.provideFollowups(result).length);
  assert.ok(f.disposed());
});

test('history includes only paired user and Markdown assistant messages from this participant and root', async () => {
  let history;
  const f = fixture(async turn => { history = turn.history; });
  const reply = new ChatResponseTurn('/project', 'first');
  reply.response.push({ value: { value: 'tool output' } }, new ChatResponseMarkdownPart(' second'));
  const legacy = new ChatResponseTurn(undefined, 'legacy'); delete legacy.result.metadata;
  await f.request({ history: [new ChatRequestTurn('keep'), reply, new ChatRequestTurn('foreign project'), new ChatResponseTurn('/other', 'secret'),
    new ChatRequestTurn('legacy'), legacy, new ChatRequestTurn('foreign request', 'other'), new ChatResponseTurn('/project', 'no'),
    new ChatRequestTurn('foreign reply'), new ChatResponseTurn('/project', 'no', 'other'), new ChatRequestTurn('unanswered')] });
  assert.deepEqual(history, [{ role: 'user', content: 'keep' }, { role: 'assistant', content: 'first second' }]);
});

test('caps history at four recent exchanges and truncates each message', async () => {
  let history;
  const f = fixture(async turn => { history = turn.history; });
  const turns = Array.from({ length: 10 }, (_, n) => [new ChatRequestTurn(`${n}${'q'.repeat(2000)}`), new ChatResponseTurn('/project', 'a'.repeat(5000))]).flat();
  await f.request({ history: turns });
  assert.deepEqual(history.filter(m => m.role === 'user').map(m => [m.content[0], m.content.length]), ['6','7','8','9'].map(n => [n, 1000]));
  assert.equal(history.filter(m => m.role === 'assistant' && m.content.length === 2000).length, 4);
});

test('chat settings and actions buttons do not call the model', async () => {
  let selected;
  const f = fixture(assert.fail, async e => { selected = e; });
  assert.equal(f.registered['plasma.openChat'], undefined);
  f.focus(undefined);
  await f.request({ command: 'settings' }); assert.equal(selected, f.source);
  await f.request({ command: 'actions' }); assert.equal(f.events.pop()[1].command, 'plasma.actions');
  assert.deepEqual(await f.request({ prompt: ' ' }), {});
});

test('refuses outside-workspace, closed, and untrusted sources even with another project visible', async () => {
  const f = fixture();
  f.focus(editor('')); f.focus(undefined);
  assert.match((await f.request()).errorDetails.message, /source file/);
  f.focus(f.source); f.source.document.isClosed = true;
  assert.match((await f.request()).errorDetails.message, /source file/);
  f.source.document.isClosed = false; f.vscode.workspace.isTrusted = false;
  assert.match((await f.request()).errorDetails.message, /Trust/);
});

test('pre-cancel skips work; mid-turn cancellation aborts and drops late output and history metadata', async () => {
  let turn, finish;
  const f = fixture(opts => { turn = opts; return new Promise(resolve => { finish = resolve; }); });
  assert.deepEqual(await f.request({ cancelled: true }), {}); assert.equal(turn, undefined);
  const result = f.request(); f.cancel();
  assert.ok(turn.signal.aborted); turn.onText('late'); turn.onActivity('late'); finish();
  assert.deepEqual(await result, {}); assert.deepEqual(f.events, []); assert.ok(f.disposed());
});

test('reports Plasma errors on the turn without recording it as completed', async () => {
  const f = fixture(async () => { throw Error('Plasma unavailable'); });
  const result = await f.request();
  assert.deepEqual(result, { errorDetails: { message: 'Plasma unavailable' } });
  assert.deepEqual(f.participant.followupProvider.provideFollowups(result), []);
  assert.ok(f.disposed());
});
