'use strict';

const fs = require('node:fs');
const path = require('node:path');

const MAX_LINES = 200;
const MAX_CHARS = 16000;
const fields = {
  context: ['path', 'start_line', 'end_line'],
  reveal: ['path', 'start_line', 'end_line'],
  split: ['direction'],
  file_tree: [],
  find_files: [],
  edit: ['path', 'start_line', 'end_line', 'text', 'version'],
};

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

async function confineRelativeFile(folder, input) {
  const base = filePath(folder?.uri);
  const root = await fs.promises.realpath(base);
  check(typeof input === 'string' && input.trim() && !input.includes('\0') &&
    !path.isAbsolute(input) && !path.win32.isAbsolute(input) && !/^[a-z][a-z0-9+.-]*:/i.test(input) &&
    !input.split(/[\\/]/).includes('..'), 'Expected a workspace-relative path');
  const file = path.resolve(base, input);
  check(inside(base, file) || inside(root, file), 'Path outside workspace folder');
  const real = await fs.promises.realpath(file);
  check(real !== root && inside(root, real), 'Path outside workspace folder');
  check((await fs.promises.stat(real)).isFile(), 'Expected a regular file');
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

const markColors = {
  Reviewing: 'editorInfo.foreground', Editing: 'editorWarning.foreground', Applied: 'testing.iconPassed',
};

function editMarks(vscode, doc, signal) {
  const { window } = vscode;
  const views = new Map(window.visibleTextEditors.filter(e => e.document === doc).map(e => [e, undefined]));
  let listener, timer;
  function dispose() {
    clearTimeout(timer);
    for (const mark of views.values()) mark?.dispose();
    views.clear();
    listener?.dispose();
    signal?.removeEventListener('abort', dispose);
  }
  if (views.size) {
    listener = window.onDidChangeVisibleTextEditors(visible => {
      for (const [editor, mark] of views) {
        if (!visible.includes(editor)) { mark?.dispose(); views.delete(editor); }
      }
      if (!views.size) dispose();
    });
    signal?.addEventListener('abort', dispose, { once: true });
  }
  function show(phase, range) {
    for (const [editor, previous] of views) {
      previous?.dispose();
      const color = new vscode.ThemeColor(markColors[phase]);
      const mark = window.createTextEditorDecorationType({
        isWholeLine: true, borderStyle: 'solid', borderWidth: '0 0 0 2px', borderColor: color,
        after: { contentText: `  ${phase}`, color, fontStyle: 'italic' },
      });
      views.set(editor, mark);
      editor.setDecorations(mark, [range]);
    }
    if (phase === 'Applied' && views.size) timer = setTimeout(dispose, 1200);
  }
  return { show, dispose };
}

function createTools(vscode, folder, source, { allowEdit = false, signal } = {}) {
  const base = filePath(folder.uri);
  const root = fs.realpathSync(base);
  const { workspace, window, Position, Range } = vscode;

  async function confined(file) {
    check(inside(base, file) || inside(root, file), 'Path outside workspace folder');
    const real = await fs.promises.realpath(file);
    check(real !== root && inside(root, real), 'Path outside workspace folder');
    check((await fs.promises.stat(real)).isFile(), 'Expected a regular file');
    return real;
  }

  return async function run(name, args = {}) {
    check(!signal?.aborted, 'Cancelled');
    check(typeof name === 'string' && Object.hasOwn(fields, name), 'Unknown editor tool');
    check(args !== null && typeof args === 'object' && [Object.prototype, null].includes(Object.getPrototypeOf(args)) &&
      Object.keys(args).every(k => fields[name].includes(k)), 'Invalid tool arguments');
    if (name === 'split' || name === 'file_tree' || name === 'find_files') {
      await confined(filePath(source?.document?.uri));
      check(!signal?.aborted, 'Cancelled');
      check(!source.document.isClosed && window.activeTextEditor === source, 'Source editor is no longer active');
      if (name === 'split') {
        check(args.direction === 'horizontal' || args.direction === 'vertical', 'Invalid split direction');
        await vscode.commands.executeCommand(args.direction === 'horizontal'
          ? 'workbench.action.splitEditorDown' : 'workbench.action.splitEditorRight');
      } else if (name === 'file_tree') {
        await vscode.commands.executeCommand('revealInExplorer', folder.uri);
      } else {
        await vscode.commands.executeCommand('workbench.action.quickOpen');
      }
      return { opened: true };
    }
    const { path: input, start_line: start, end_line: end, text, version } = args;
    if (name === 'edit') {
      check(allowEdit === true, 'Editing is disabled');
      check(typeof text === 'string' && Number.isSafeInteger(version) && version > 0, 'Expected text and a positive integer version');
    }
    for (const n of [start, end]) {
      check((name === 'context' && n === undefined) || (Number.isSafeInteger(n) && n > 0), 'Expected positive integer line numbers');
    }
    let file;
    if (input === undefined && name === 'context') {
      file = filePath(source?.document?.uri);
    } else {
      check(typeof input === 'string' && input.trim() && !input.includes('\0') &&
        !path.isAbsolute(input) && !path.win32.isAbsolute(input) && !/^[a-z][a-z0-9+.-]*:/i.test(input) &&
        !input.split(/[\\/]/).includes('..'), 'Expected a workspace-relative path');
      file = path.resolve(base, input);
    }
    const real = await confined(file);
    const relative = path.relative(inside(base, file) ? base : root, file);
    const candidates = [source?.document, ...workspace.textDocuments].filter(d =>
      d && !d.isClosed && d.uri.scheme === 'file' && !d.uri.query && !d.uri.fragment);
    const doc = candidates.find(d => d.uri.fsPath === file) ?? candidates.find(d => d.uri.fsPath === real) ??
      await workspace.openTextDocument(vscode.Uri.file(real));
    async function verifyTarget() {
      check(await confined(file) === real && await confined(filePath(doc.uri)) === real, 'Target changed');
      check(!doc.isClosed, 'Document was closed');
    }
    await verifyTarget();
    check(!signal?.aborted, 'Cancelled');
    const result = () => ({ path: relative, start_line: first, end_line: last, version: doc.version });
    let first = start ?? 1;
    let last = end ?? (start === undefined ? doc.lineCount : first);
    let range;
    if (name === 'context' && input === undefined && start === undefined && end === undefined) {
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
    if (name === 'context' && last - first + 1 > MAX_LINES) {
      last = first + MAX_LINES - 1;
      range = new Range(range?.start ?? new Position(first - 1, 0), doc.lineAt(last - 1).range.end);
      truncated = true;
    }
    range ??= new Range(new Position(first - 1, 0), doc.lineAt(last - 1).range.end);
    if (name === 'context') {
      const limit = doc.offsetAt(range.start) + MAX_CHARS;
      if (doc.offsetAt(range.end) > limit) {
        range = new Range(range.start, doc.positionAt(limit));
        last = range.end.line + 1;
        truncated = true;
      }
      return { ...result(), text: doc.getText(range), truncated };
    }
    if (name === 'reveal') {
      const editor = await window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preserveFocus: true });
      editor.selection = new vscode.Selection(range.start, range.end);
      editor.revealRange(range);
      revealPulse(vscode, editor, range, signal);
      return result();
    }

    check(doc.version === version, 'Document version changed; read context again');
    const replacement = text.replace(/\r\n|\r|\n/g, doc.eol === vscode.EndOfLine.CRLF ? '\r\n' : '\n');
    const label = 'Apply replacement';
    const marks = editMarks(vscode, doc, signal);
    try {
      marks.show('Reviewing', range);
      const choice = await window.showWarningMessage(
        `Replace lines ${first}–${last} of ${JSON.stringify(relative)} (version ${version})?`,
        { modal: true, detail: `Exact replacement (JSON string):\n${JSON.stringify(replacement)}` }, label);
      check(choice === label, 'Edit was not approved');
      await verifyTarget();
      check(!signal?.aborted, 'Cancelled');
      check(doc.version === version, 'Document version changed; read context again');
      const edit = new vscode.WorkspaceEdit();
      edit.replace(doc.uri, range, replacement);
      marks.show('Editing', range);
      check(await workspace.applyEdit(edit), 'VS Code rejected the edit');
      const end = doc.positionAt(doc.offsetAt(range.start) + replacement.length);
      marks.show('Applied', new Range(range.start, end));
      return result();
    } catch (error) {
      marks.dispose();
      throw error;
    }
  };
}

module.exports = { createTools, confineRelativeFile, revealPulse };
