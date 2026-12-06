'use strict';

const fs = require('node:fs');
const path = require('node:path');

const MAX_LINES = 200;
const MAX_CHARS = 16000;
const CONTEXT_OPTIONS = ['path', 'start_line', 'end_line', 'signal'];

function check(ok, message) {
  if (!ok) throw new Error(message);
}

function inside(root, target) {
  const rel = path.relative(root, target);
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel);
}

function filePath(uri) {
  check(uri?.scheme === 'file' && !uri.query && !uri.fragment && path.isAbsolute(uri.fsPath), 'Expected a local file URI');
  return uri.fsPath;
}

function resolveRelativeFile(base, input) {
  check(typeof input === 'string' && input.trim() && !input.includes('\0') &&
    !path.isAbsolute(input) && !path.win32.isAbsolute(input) && !/^[a-z][a-z0-9+.-]*:/i.test(input) &&
    !input.split(/[\\/]/).includes('..'), 'Expected a workspace-relative path');
  return path.resolve(base, input);
}

async function confineFile(base, root, file) {
  check(inside(base, file) || inside(root, file), 'Path outside workspace folder');
  const real = await fs.promises.realpath(file);
  check(real !== root && inside(root, real), 'Path outside workspace folder');
  check((await fs.promises.stat(real)).isFile(), 'Expected a regular file');
  return real;
}

async function confineRelativeFile(folder, input) {
  const base = filePath(folder?.uri);
  const root = await fs.promises.realpath(base);
  const file = resolveRelativeFile(base, input);
  const real = await confineFile(base, root, file);
  return { real, relative: path.relative(inside(base, file) ? base : root, file) };
}

function revealPulse(vscode, editor, range, signal) {
  const window = vscode?.window;
  if (!window?.createTextEditorDecorationType || !vscode?.ThemeColor || typeof editor?.setDecorations !== 'function' || signal?.aborted) {
    return () => {};
  }
  let mark = window.createTextEditorDecorationType({
    isWholeLine: true,
    backgroundColor: new vscode.ThemeColor('editor.findMatchHighlightBackground'),
    borderStyle: 'solid',
    borderWidth: '0 0 0 2px',
    borderColor: new vscode.ThemeColor('editorInfo.foreground'),
  });
  let fadeTimer, clearTimer, listener, done = false;
  function dispose() {
    if (done) return;
    done = true;
    clearTimeout(fadeTimer);
    clearTimeout(clearTimer);
    mark?.dispose();
    mark = undefined;
    listener?.dispose();
    listener = undefined;
    signal?.removeEventListener('abort', dispose);
  }
  editor.setDecorations(mark, [range]);
  if (typeof window.onDidChangeVisibleTextEditors === 'function') {
    listener = window.onDidChangeVisibleTextEditors(visible => {
      if (!visible.includes(editor)) dispose();
    });
  }
  signal?.addEventListener('abort', dispose, { once: true });
  fadeTimer = setTimeout(() => {
    if (done) return;
    mark?.dispose();
    mark = window.createTextEditorDecorationType({
      isWholeLine: true,
      backgroundColor: new vscode.ThemeColor('editor.rangeHighlightBackground'),
      borderStyle: 'solid',
      borderWidth: '0 0 0 2px',
      borderColor: new vscode.ThemeColor('editorInfo.foreground'),
    });
    editor.setDecorations(mark, [range]);
    clearTimer = setTimeout(dispose, 450);
  }, 1350);
  return dispose;
}

async function readContext(vscode, folder, source, options = {}) {
  check(options !== null && typeof options === 'object' && [Object.prototype, null].includes(Object.getPrototypeOf(options)) &&
    Object.keys(options).every(k => CONTEXT_OPTIONS.includes(k)), 'Invalid context arguments');
  const { path: input, start_line: start, end_line: end, signal } = options;
  check(!signal?.aborted, 'Cancelled');
  for (const n of [start, end]) {
    check(n === undefined || (Number.isSafeInteger(n) && n > 0), 'Expected positive integer line numbers');
  }
  const base = filePath(folder?.uri);
  const root = await fs.promises.realpath(base);
  const { workspace, Position, Range } = vscode;
  const file = input === undefined ? filePath(source?.document?.uri) : resolveRelativeFile(base, input);
  const real = await confineFile(base, root, file);
  const relative = path.relative(inside(base, file) ? base : root, file);
  const candidates = [source?.document, ...workspace.textDocuments].filter(d =>
    d && !d.isClosed && d.uri.scheme === 'file' && !d.uri.query && !d.uri.fragment);
  const doc = candidates.find(d => d.uri.fsPath === file) ?? candidates.find(d => d.uri.fsPath === real) ??
    await workspace.openTextDocument(vscode.Uri.file(real));
  check(await confineFile(base, root, file) === real && await confineFile(base, root, filePath(doc.uri)) === real, 'Target changed');
  check(!doc.isClosed, 'Document was closed');
  check(!signal?.aborted, 'Cancelled');
  let first = start ?? 1;
  let last = end ?? (start === undefined ? doc.lineCount : first);
  let range;
  if (input === undefined && start === undefined && end === undefined) {
    check(doc === source.document, 'Source document is no longer open');
    const selection = source.selection;
    if (selection.isEmpty) {
      first = Math.max(1, selection.active.line + 1 - 20);
      last = Math.min(doc.lineCount, selection.active.line + 1 + 20);
    } else {
      range = selection;
      first = selection.start.line + 1;
      last = selection.end.line + 1;
    }
  }
  check(first <= last && last <= doc.lineCount, 'Line range outside document');
  let truncated = false;
  if (last - first + 1 > MAX_LINES) {
    last = first + MAX_LINES - 1;
    range = new Range(range?.start ?? new Position(first - 1, 0), doc.lineAt(last - 1).range.end);
    truncated = true;
  }
  range ??= new Range(new Position(first - 1, 0), doc.lineAt(last - 1).range.end);
  const limit = doc.offsetAt(range.start) + MAX_CHARS;
  if (doc.offsetAt(range.end) > limit) {
    range = new Range(range.start, doc.positionAt(limit));
    last = range.end.line + 1;
    truncated = true;
  }
  return { path: relative, start_line: first, end_line: last, version: doc.version, text: doc.getText(range), truncated };
}

module.exports = { readContext, confineRelativeFile, revealPulse };
