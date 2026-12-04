'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createTools } = require('../editor');

class Position {
  constructor(line, character) { Object.assign(this, { line, character }); }
}
class Range {
  constructor(start, end) { Object.assign(this, { start, end }); }
}
class Selection extends Range {
  get active() { return this.end; }
  get isEmpty() { return this.start.line === this.end.line && this.start.character === this.end.character; }
}
class WorkspaceEdit {
  replace(uri, range, text) { this.change = { uri, range, text }; }
}
const pos = (line, character) => new Position(line, character);
const uri = fsPath => ({ scheme: 'file', fsPath });

async function fixture(t, text = 'first\nlive second\nlast') {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'plasma-editor-'));
  const root = path.join(await fs.realpath(dir), 'root');
  const file = path.join(root, 'a.js');
  await fs.mkdir(root);
  await fs.writeFile(file, 'on disk');
  t.after(() => fs.rm(dir, { recursive: true, force: true }));
  const lines = text.split('\n');
  const doc = {
    uri: uri(file), version: 3, lineCount: lines.length, eol: 1,
    lineAt(i) { return { text: lines[i], range: new Range(pos(i, 0), pos(i, lines[i].length)) }; },
    offsetAt(p) { return lines.slice(0, p.line).reduce((n, s) => n + s.length + 1, p.character); },
    positionAt(i) { const parts = text.slice(0, i).split('\n'); return pos(parts.length - 1, parts.at(-1).length); },
    getText(r) { assert.ok(r, 'never request an entire unbounded document'); return text.slice(this.offsetAt(r.start), this.offsetAt(r.end)); },
  };
  const source = { document: doc, selection: new Selection(pos(1, 0), pos(1, 4)) };
  const shown = [], prompts = [], changes = [], opens = [];
  const target = { revealRange(r) { this.revealed = r; } };
  const vscode = {
    Uri: { file: uri }, Position, Range, Selection, WorkspaceEdit, ViewColumn: { Beside: -2 }, EndOfLine: { LF: 1, CRLF: 2 },
    window: {
      activeTextEditor: source, visibleTextEditors: [],
      async showTextDocument(d, opts) { shown.push({ d, opts }); return target; },
      async showWarningMessage(...args) { prompts.push(args); return args[2]; },
    },
    workspace: {
      textDocuments: [doc],
      async openTextDocument(u) { opens.push(u); assert.equal(u.fsPath, file); return doc; },
      async applyEdit(e) { changes.push(e.change); doc.version++; return true; },
    },
  };
  const tools = (allowEdit, signal) => createTools(vscode, { uri: uri(root) }, source, { allowEdit, signal });
  return { dir, root, file, doc, source, target, shown, prompts, changes, opens, vscode, tools };
}

const edit = { path: 'a.js', start_line: 2, end_line: 2, text: 'one\ntwo\n', version: 3 };

function watchMarks(f) {
  const { window } = f.vscode, listeners = new Set(), marks = [];
  f.vscode.ThemeColor = class { constructor(id) { this.id = id; } };
  window.visibleTextEditors = [f.source];
  window.onDidChangeVisibleTextEditors = fn => { listeners.add(fn); return { dispose: () => listeners.delete(fn) }; };
  window.createTextEditorDecorationType = opts => ({ phase: opts.after.contentText.trim(), dispose() { this.disposed = true; } });
  f.source.setDecorations = (mark, [range]) => { mark.range = range; marks.push(mark); };
  return { marks, listeners, visible(...editors) {
    window.visibleTextEditors = editors;
    for (const fn of listeners) fn(editors);
  } };
}

test('visible edit marks follow review, apply and success without moving focus or selection', async t => {
  const f = await fixture(t), { marks, listeners } = watchMarks(f);
  const { window, workspace } = f.vscode, selection = f.source.selection;
  window.activeTextEditor = undefined;
  window.showWarningMessage = async (...args) => {
    assert.deepEqual(marks.map(m => m.phase), ['Reviewing']);
    return args[2];
  };
  workspace.applyEdit = async () => {
    assert.deepEqual(marks.map(m => m.phase), ['Reviewing', 'Editing']);
    assert.ok(marks[0].disposed);
    f.doc.positionAt = () => pos(3, 0);
    return true;
  };
  await f.tools(true)('edit', edit);
  assert.deepEqual(marks.map(m => m.phase), ['Reviewing', 'Editing', 'Applied']);
  assert.ok(marks[1].disposed && !marks[2].disposed);
  assert.deepEqual(marks[2].range, new Range(pos(1, 0), pos(3, 0)));
  assert.equal(f.shown.length, 0);
  assert.equal(f.source.selection, selection);
  assert.equal(window.activeTextEditor, undefined);
  await new Promise(resolve => setTimeout(resolve, 1250));
  assert.ok(marks[2].disposed);
  assert.equal(listeners.size, 0);
});

test('review marks are removed on cancel, rejection, or hide and never reapplied to a reopened editor', async t => {
  for (const action of ['cancel', 'decline', 'hide', 'apply failure']) {
    const f = await fixture(t), ac = new AbortController(), { marks, visible, listeners } = watchMarks(f);
    f.vscode.window.showWarningMessage = async (...args) => {
      assert.equal(marks[0].phase, 'Reviewing');
      if (action === 'hide') { visible(); visible(f.source); }
      if (action === 'cancel') ac.abort();
      if (action === 'hide' || action === 'cancel') assert.ok(marks[0].disposed);
      return action === 'decline' ? undefined : args[2];
    };
    if (action === 'apply failure') f.vscode.workspace.applyEdit = async () => false;
    const request = f.tools(true, ac.signal)('edit', edit);
    if (action === 'hide') await request; else await assert.rejects(request);
    assert.deepEqual(marks.map(m => m.phase), action === 'apply failure' ? ['Reviewing', 'Editing'] : ['Reviewing']);
    assert.ok(marks.every(m => m.disposed));
    assert.equal(listeners.size, 0);
    assert.equal(f.shown.length, 0);
  }
});

test('context reads the captured live selection and explicit whole lines', async t => {
  const f = await fixture(t);
  const tool = f.tools(false);
  assert.deepEqual(await tool('context'), { path: 'a.js', start_line: 2, end_line: 2, text: 'live', version: 3, truncated: false });
  assert.equal((await tool('context', { path: 'a.js', start_line: 2, end_line: 3 })).text, 'live second\nlast');
  assert.equal(f.shown.length, 0);
});

test('requested alias wins over another open buffer for the same real file', async t => {
  const f = await fixture(t);
  const alias = path.join(f.root, 'alias.js');
  await fs.symlink(f.file, alias);
  const dirtyAlias = { ...f.doc, uri: uri(alias), version: 7, getText: () => 'alias text' };
  f.vscode.workspace.textDocuments.push(dirtyAlias);
  const tool = f.tools(false);
  const context = await tool('context', { path: 'alias.js' });
  assert.deepEqual([context.path, context.text, context.version], ['alias.js', 'alias text', 7]);
  assert.equal(f.opens.length, 0);
});

test('a file without an open buffer is opened as a document, not shown', async t => {
  const f = await fixture(t);
  f.source.document = undefined;
  f.vscode.workspace.textDocuments = [];
  const result = await f.tools(false)('context', { path: 'a.js' });
  assert.equal(result.version, 3);
  assert.deepEqual(f.opens, [uri(f.file)]);
  assert.equal(f.shown.length, 0);
});

test('reveal shows the requested range beside the active editor without taking focus', async t => {
  const f = await fixture(t);
  await f.tools(false)('reveal', { path: 'a.js', start_line: 2, end_line: 3 });
  assert.equal(f.shown.length, 1);
  assert.equal(f.shown[0].opts.viewColumn, -2);
  assert.equal(f.shown[0].opts.preserveFocus, true);
  for (const range of [f.target.selection, f.target.revealed]) {
    assert.deepEqual(range.start, pos(1, 0));
    assert.deepEqual(range.end, pos(2, 4));
  }
});

test('layout tools dispatch only fixed actions for the active, confined source', async t => {
  const f = await fixture(t), run = f.tools(), calls = [];
  f.vscode.commands = { executeCommand: async (...args) => { calls.push(args); return 'not for the model'; } };
  for (const direction of ['horizontal', 'vertical']) await run('split', { direction });
  await run('file_tree');
  assert.deepEqual(await run('find_files'), { opened: true });
  assert.deepEqual(calls, [['workbench.action.splitEditorDown'], ['workbench.action.splitEditorRight'],
    ['revealInExplorer', uri(f.root)], ['workbench.action.quickOpen']]);
  for (const [tool, args] of [['split', {}], ['split', { direction: 'other' }], ['file_tree', { path: '..' }],
    ['find_files', { command: 'arbitrary' }]]) await assert.rejects(run(tool, args));
  f.vscode.window.activeTextEditor = undefined;
  await assert.rejects(run('split', { direction: 'vertical' }), /no longer active/);
  f.vscode.window.activeTextEditor = f.source;
  const outside = path.join(f.dir, 'other.js');
  await fs.writeFile(outside, '');
  await fs.symlink(outside, path.join(f.root, 'link.js'));
  f.doc.uri = uri(path.join(f.root, 'link.js'));
  await assert.rejects(run('file_tree'), /outside workspace/);
  assert.equal(calls.length, 4);
});

test('edit previews exact text, applies only the approved range, never saves or shows', async t => {
  const f = await fixture(t);
  await f.tools(true)('edit', edit);
  const [[message, options]] = f.prompts;
  assert.match(message, /a\.js/);
  assert.equal(options.modal, true);
  assert.ok(options.detail.includes(JSON.stringify(edit.text)));
  assert.deepEqual(f.changes, [{ uri: f.doc.uri, range: new Range(pos(1, 0), pos(1, 11)), text: edit.text }]);
  assert.equal(f.shown.length, 0);
  assert.equal(await fs.readFile(f.file, 'utf8'), 'on disk');
});

test('edit fails closed on disabled edits, stale version, dismissal, or changes during confirmation', async t => {
  const f = await fixture(t);
  for (const flag of [false, 'true', undefined]) await assert.rejects(f.tools(flag)('edit', edit));
  const tool = f.tools(true);
  await assert.rejects(tool('edit', { ...edit, version: 2 }));
  assert.equal(f.prompts.length, 0);
  f.vscode.window.showWarningMessage = async () => undefined;
  await assert.rejects(tool('edit', edit));
  f.vscode.window.showWarningMessage = async (...args) => { f.doc.version++; return args[2]; };
  await assert.rejects(tool('edit', edit));
  assert.equal(f.changes.length, 0);
});

test('context bounds cursor windows, long selections, and a single long line', async t => {
  const f = await fixture(t, Array.from({ length: 400 }, (_, i) => String(i)).join('\n'));
  f.source.selection = new Selection(pos(210, 0), pos(210, 0));
  const cursor = await f.tools(false)('context');
  assert.deepEqual([cursor.start_line, cursor.end_line], [191, 231]);
  f.source.selection = new Selection(pos(0, 0), pos(399, 3));
  const selection = await f.tools(false)('context');
  assert.equal(selection.truncated, true);
  assert.equal(selection.text.split('\n').length, 200);
  const big = await fixture(t, 'a'.repeat(20000));
  const line = await big.tools(false)('context', { path: 'a.js' });
  assert.equal(line.truncated, true);
  assert.equal(line.text.length, 16000);
});

test('invalid paths, tools, versions, and line ranges cannot trigger UI or edits', async t => {
  const f = await fixture(t);
  const tool = f.tools(true);
  for (const p of ['../root/a.js', '', '/etc/passwd', 'C:\\test', 'file:///tmp/x', '.', 'a\0b']) {
    await assert.rejects(tool('context', { path: p }));
  }
  for (const args of [null, [], 0, 'abc', { extra: 'x' }, { path: 0 }, { start_line: 0 },
    { start_line: '1' }, { end_line: 1.1 }, { start_line: 3, end_line: 1 }, { end_line: 4 }]) {
    await assert.rejects(tool('context', args));
  }
  await assert.rejects(tool('toString', {}));
  await assert.rejects(tool('reveal', { path: 'a.js', start_line: 1 }));
  await assert.rejects(tool('edit', { ...edit, version: '3' }));
  await assert.rejects(tool('edit', { ...edit, text: null }));
  assert.deepEqual([f.opens, f.shown, f.prompts, f.changes], [[], [], [], []]);
});

test('rejects file and directory symlink escapes, including captured source', async t => {
  const f = await fixture(t);
  const outside = path.join(f.dir, 'root-other');
  await fs.mkdir(outside);
  await fs.writeFile(path.join(outside, 'secret'), 'outside');
  const link = path.join(f.root, 'link');
  await fs.symlink(path.join(outside, 'secret'), link);
  await fs.symlink(outside, path.join(f.root, 'dirlink'));
  f.doc.uri = uri(link);
  const tool = f.tools(true);
  for (const p of ['link', 'dirlink/secret']) {
    await assert.rejects(tool('context', { path: p }), /outside/i);
    await assert.rejects(tool('reveal', { path: p, start_line: 1, end_line: 1 }), /outside/i);
    await assert.rejects(tool('edit', { ...edit, path: p }), /outside/i);
  }
  await assert.rejects(tool('context'), /outside/i);
  assert.deepEqual([f.opens, f.shown, f.prompts, f.changes], [[], [], [], []]);
});

test('rechecks symlinks after approval and honors cancellation before applying', async t => {
  const f = await fixture(t);
  const link = path.join(f.root, 'alias.js');
  await fs.symlink(f.file, link);
  const tool = f.tools(true);
  assert.equal((await tool('context', { path: 'alias.js', start_line: 2 })).text, 'live second');
  const other = path.join(f.dir, 'outside');
  await fs.writeFile(other, 'outside');
  f.vscode.window.showWarningMessage = async (...args) => {
    await fs.unlink(link);
    await fs.symlink(other, link);
    return args[2];
  };
  await assert.rejects(tool('edit', { ...edit, path: 'alias.js' }), /outside|changed/i);
  const ac = new AbortController();
  f.vscode.window.showWarningMessage = async (...args) => { ac.abort(); return args[2]; };
  await assert.rejects(f.tools(true, ac.signal)('edit', edit), /cancel/i);
  assert.equal(f.changes.length, 0);
});

test('reveal pulses a highlight decoration that fades and disposes cleanly, including on abort', async t => {
  const f = await fixture(t);
  const listeners = new Set(), marks = [];
  f.vscode.ThemeColor = class { constructor(id) { this.id = id; } };
  f.vscode.window.onDidChangeVisibleTextEditors = fn => { listeners.add(fn); return { dispose: () => listeners.delete(fn) }; };
  f.vscode.window.createTextEditorDecorationType = opts => ({ bg: opts.backgroundColor.id, dispose() { this.disposed = true; } });
  f.target.setDecorations = (mark, [range]) => { mark.range = range; marks.push(mark); };

  const ac = new AbortController();
  await f.tools(false, ac.signal)('reveal', { path: 'a.js', start_line: 2, end_line: 3 });
  assert.equal(marks.length, 1);
  assert.equal(marks[0].bg, 'editor.findMatchHighlightBackground');
  assert.ok(!marks[0].disposed);
  ac.abort();
  assert.ok(marks[0].disposed);
  assert.equal(listeners.size, 0);

  marks.length = 0;
  await f.tools(false)('reveal', { path: 'a.js', start_line: 2, end_line: 3 });
  assert.equal(marks.length, 1);
  await new Promise(resolve => setTimeout(resolve, 1900));
  assert.equal(marks.length, 2);
  assert.deepEqual(marks.map(m => m.bg), ['editor.findMatchHighlightBackground', 'editor.rangeHighlightBackground']);
  assert.ok(marks.every(m => m.disposed));
  assert.equal(listeners.size, 0);
});
