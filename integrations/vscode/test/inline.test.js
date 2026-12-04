'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { registerInline } = require('../inline');

test('anchored answer preserves source; dismissal aborts outstanding work', async () => {
  const cmds = {}, threads = [];
  const selection = { start: {line: 2}, isEqual: x => x === selection };
  const document = { uri: {scheme:'file'}, version:1 }, editor = {document, selection};
  const vscode = { window: { activeTextEditor: editor, showInputBox: async () => 'Explain the selection' },
    workspace: { isTrusted: true, getWorkspaceFolder: () => ({}), asRelativePath: () => 'a.js' },
    comments: { createCommentController: () => ({createCommentThread: (uri,range) => {const t={uri,range,dispose(){this.closed=true;}}; threads.push(t); return t;}}) },
    commands: {registerCommand:(id,fn) => {cmds[id]=fn;}}, CommentMode:{Preview:0}, CommentThreadCollapsibleState:{Expanded:1}, MarkdownString:class {constructor(value){this.value=value;}} };
  let signal;
  registerInline(vscode,{subscriptions:[]},async q => { signal=q.signal; assert.equal(q.editor,editor); q.onActivity('Reading code'); q.onText('A '); q.onText('**reason**'); });
  await cmds['plasma.inline']();
  assert.equal(threads[0].range,selection); assert.equal(threads[0].comments[1].body.value,'A **reason**');
  cmds['plasma.dismissInline'](threads[0]); assert.ok(signal.aborted && threads[0].closed);
  vscode.window.showInputBox=async()=>undefined; await cmds['plasma.inline'](); assert.equal(threads.length,1);
});

test('inline ask decorates source range, streams tool progress before text, and cleans up on completion or dismissal', async () => {
  const cmds = {}, threads = [], marks = [], listeners = new Set();
  const selection = { start: { line: 4 }, isEqual: x => x === selection };
  const document = { uri: { scheme: 'file' }, version: 1 };
  const editor = { document, selection, setDecorations(mark, ranges) { mark.ranges = ranges; marks.push(mark); } };
  const vscode = {
    ThemeColor: class { constructor(id) { this.id = id; } },
    window: {
      activeTextEditor: editor,
      showInputBox: async () => 'Check this loop',
      createTextEditorDecorationType: opts => ({ opts, dispose() { this.disposed = true; } }),
      onDidChangeVisibleTextEditors: fn => { listeners.add(fn); return { dispose: () => listeners.delete(fn) }; },
    },
    workspace: { isTrusted: true, getWorkspaceFolder: () => ({}), asRelativePath: () => 'loop.js' },
    comments: { createCommentController: () => ({ createCommentThread: (uri, range) => { const t = { uri, range, dispose() { this.closed = true; } }; threads.push(t); return t; } }) },
    commands: { registerCommand: (id, fn) => { cmds[id] = fn; } },
    CommentMode: { Preview: 0 },
    CommentThreadCollapsibleState: { Expanded: 1 },
    MarkdownString: class { constructor(value) { this.value = value; } },
  };
  let release;
  let mode = 'complete';
  registerInline(vscode, { subscriptions: [] }, async q => {
    assert.equal(marks.length, mode === 'complete' ? 1 : 2);
    assert.ok(!marks.at(-1).disposed);
    q.onToolUpdate({ toolCallId: '1', title: 'Read loop.js', status: 'in_progress' });
    assert.match(threads.at(-1).label, /Read loop\.js/);
    assert.equal(threads.at(-1).comments[1].body.value, '*Read loop.js…*');
    if (mode === 'dismiss') {
      await new Promise(resolve => { release = resolve; });
      return;
    }
    q.onText('Looks ');
    q.onText('**safe**');
  });

  await cmds['plasma.inline']();
  assert.equal(threads[0].label, 'Plasma');
  assert.equal(threads[0].comments[1].body.value, 'Looks **safe**');
  assert.ok(marks[0].disposed);
  assert.equal(listeners.size, 0);

  mode = 'dismiss';
  const pending = cmds['plasma.inline']();
  await new Promise(setImmediate);
  assert.ok(!marks[1].disposed);
  cmds['plasma.dismissInline'](threads[1]);
  assert.ok(marks[1].disposed);
  assert.ok(threads[1].closed);
  assert.equal(listeners.size, 0);
  release();
  await pending;
});
