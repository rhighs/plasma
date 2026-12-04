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
