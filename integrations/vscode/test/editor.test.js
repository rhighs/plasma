'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { readContext, confineRelativeFile, revealPulse } = require('../editor');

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
  const opens = [];
  const folder = { uri: uri(root) };
  const vscode = {
    Uri: { file: uri }, Position, Range, Selection,
    window: { activeTextEditor: source, visibleTextEditors: [] },
    workspace: {
      textDocuments: [doc],
      async openTextDocument(u) { opens.push(u); assert.equal(u.fsPath, file); return doc; },
    },
  };
  const context = options => readContext(vscode, folder, source, options);
  return { dir, root, file, folder, doc, source, opens, vscode, context };
}

test('readContext reads the captured live selection and explicit whole lines', async t => {
  const f = await fixture(t);
  assert.deepEqual(await f.context(), { path: 'a.js', start_line: 2, end_line: 2, text: 'live', version: 3, truncated: false });
  assert.equal((await f.context({ path: 'a.js', start_line: 2, end_line: 3 })).text, 'live second\nlast');
});

test('requested alias wins over another open buffer for the same real file', async t => {
  const f = await fixture(t);
  const alias = path.join(f.root, 'alias.js');
  await fs.symlink(f.file, alias);
  const dirtyAlias = { ...f.doc, uri: uri(alias), version: 7, getText: () => 'alias text' };
  f.vscode.workspace.textDocuments.push(dirtyAlias);
  const context = await f.context({ path: 'alias.js' });
  assert.deepEqual([context.path, context.text, context.version], ['alias.js', 'alias text', 7]);
  assert.equal(f.opens.length, 0);
});

test('a file without an open buffer is opened as a document, not shown', async t => {
  const f = await fixture(t);
  f.source.document = undefined;
  f.vscode.workspace.textDocuments = [];
  const result = await f.context({ path: 'a.js' });
  assert.equal(result.version, 3);
  assert.deepEqual(f.opens, [uri(f.file)]);
});

test('readContext bounds cursor windows, long selections, and a single long line', async t => {
  const f = await fixture(t, Array.from({ length: 400 }, (_, i) => String(i)).join('\n'));
  f.source.selection = new Selection(pos(210, 0), pos(210, 0));
  const cursor = await f.context();
  assert.deepEqual([cursor.start_line, cursor.end_line], [191, 231]);
  f.source.selection = new Selection(pos(0, 0), pos(399, 3));
  const selection = await f.context();
  assert.equal(selection.truncated, true);
  assert.equal(selection.text.split('\n').length, 200);
  const big = await fixture(t, 'a'.repeat(20000));
  const line = await big.context({ path: 'a.js' });
  assert.equal(line.truncated, true);
  assert.equal(line.text.length, 16000);
});

test('invalid paths, options, and line ranges are rejected without opening documents', async t => {
  const f = await fixture(t);
  for (const p of ['../root/a.js', '', '/etc/passwd', 'C:\\test', 'file:///tmp/x', '.', 'a\0b']) {
    await assert.rejects(f.context({ path: p }));
    await assert.rejects(confineRelativeFile(f.folder, p));
  }
  for (const args of [null, [], 0, 'abc', { extra: 'x' }, { path: 0 }, { start_line: 0 },
    { start_line: '1' }, { end_line: 1.1 }, { start_line: 3, end_line: 1 }, { end_line: 4 }]) {
    await assert.rejects(f.context(args));
  }
  assert.deepEqual(f.opens, []);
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
  for (const p of ['link', 'dirlink/secret']) {
    await assert.rejects(f.context({ path: p }), /outside/i);
    await assert.rejects(confineRelativeFile(f.folder, p), /outside/i);
  }
  await assert.rejects(f.context(), /outside/i);
  assert.deepEqual(f.opens, []);
});

test('readContext honors cancellation before returning', async t => {
  const f = await fixture(t);
  const ac = new AbortController();
  ac.abort();
  await assert.rejects(f.context({ signal: ac.signal }), /cancel/i);
  assert.deepEqual(f.opens, []);
});

test('revealPulse fades and disposes cleanly on completion, dispose, abort, and hidden editor', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const listeners = new Set(), marks = [];
  const editor = { setDecorations(mark, [range]) { mark.range = range; marks.push(mark); } };
  const range = new Range(pos(1, 0), pos(2, 4));
  const vscode = {
    ThemeColor: class { constructor(id) { this.id = id; } },
    window: {
      onDidChangeVisibleTextEditors: fn => { listeners.add(fn); return { dispose: () => listeners.delete(fn) }; },
      createTextEditorDecorationType: opts => ({ bg: opts.backgroundColor.id, dispose() { this.disposed = true; } }),
    },
  };

  const ac = new AbortController();
  revealPulse(vscode, editor, range, ac.signal);
  assert.equal(marks.length, 1);
  assert.equal(marks[0].bg, 'editor.findMatchHighlightBackground');
  assert.ok(!marks[0].disposed);
  ac.abort();
  assert.ok(marks[0].disposed);
  assert.equal(listeners.size, 0);

  marks.length = 0;
  const stop = revealPulse(vscode, editor, range);
  assert.equal(marks.length, 1);
  stop();
  assert.ok(marks[0].disposed);
  t.mock.timers.tick(2000);
  assert.equal(marks.length, 1);
  assert.equal(listeners.size, 0);

  marks.length = 0;
  revealPulse(vscode, editor, range);
  for (const fn of listeners) fn([]);
  assert.ok(marks[0].disposed);
  assert.equal(listeners.size, 0);

  marks.length = 0;
  revealPulse(vscode, editor, range);
  assert.equal(marks.length, 1);
  t.mock.timers.tick(1350);
  assert.equal(marks.length, 2);
  assert.ok(marks[0].disposed && !marks[1].disposed);
  assert.deepEqual(marks.map(m => m.bg), ['editor.findMatchHighlightBackground', 'editor.rangeHighlightBackground']);
  t.mock.timers.tick(450);
  assert.ok(marks[1].disposed);
  assert.equal(listeners.size, 0);
});
