'use strict';

function registerInline(vscode, ctx, handle) {
  const { window, workspace, commands } = vscode;
  const comments = vscode.comments.createCommentController('plasma.inline', 'Plasma Inline');
  const threads = new Map();
  function close(thread) {
    const entry = threads.get(thread);
    if (!entry) return;
    entry.turn.abort();
    entry.cleanup();
    threads.delete(thread);
    thread.dispose();
  }
  async function ask() {
    const editor = window.activeTextEditor;
    if (!editor || !workspace.isTrusted || editor.document.uri.scheme !== 'file' || !workspace.getWorkspaceFolder(editor.document.uri)) return;
    const { document, selection } = editor, version = document.version;
    const question = await window.showInputBox({ title: `Ask Plasma · ${workspace.asRelativePath(document.uri)}:${selection.start.line + 1}`, placeHolder: 'Ask a question or describe a change', ignoreFocusOut: true });
    if (!question?.trim()) return;
    if (document.isClosed || version !== document.version || window.activeTextEditor !== editor || !selection.isEqual(editor.selection)) return window.showInformationMessage('The source changed. Ask again from the new selection.');
    const thread = comments.createCommentThread(document.uri, selection, []), turn = new AbortController();
    let mark, visibleListener, timer;
    const clearDecor = () => {
      mark?.dispose();
      mark = undefined;
      visibleListener?.dispose();
      visibleListener = undefined;
    };
    const cleanup = () => {
      clearInterval(timer);
      timer = undefined;
      clearDecor();
    };
    if (window.createTextEditorDecorationType && vscode.ThemeColor && typeof editor.setDecorations === 'function') {
      mark = window.createTextEditorDecorationType({
        isWholeLine: true,
        backgroundColor: new vscode.ThemeColor('editor.rangeHighlightBackground'),
        borderStyle: 'solid',
        borderWidth: '0 0 0 2px',
        borderColor: new vscode.ThemeColor('editorInfo.foreground'),
      });
      editor.setDecorations(mark, [selection]);
      if (typeof window.onDidChangeVisibleTextEditors === 'function') {
        visibleListener = window.onDidChangeVisibleTextEditors(visible => {
          if (!visible.includes(editor)) clearDecor();
        });
      }
    }
    threads.set(thread, { turn, cleanup });
    thread.canReply = false; thread.contextValue = 'plasmaInline'; thread.collapsibleState = vscode.CommentThreadCollapsibleState.Expanded;
    const user = { body: question.trim(), author: { name: 'You' }, mode: vscode.CommentMode.Preview };
    let answer = '', phase = 'Thinking';
    const started = Date.now();
    function updateLabel() {
      if (turn.signal.aborted) return;
      const elapsed = ((Date.now() - started) / 1000).toFixed(1);
      thread.label = `Plasma · ${phase} · ${elapsed}s`;
    }
    function draw(text) {
      if (!turn.signal.aborted) thread.comments = [user, { body: new vscode.MarkdownString(text), author: { name: 'Plasma' }, mode: vscode.CommentMode.Preview }];
    }
    updateLabel();
    draw('*Thinking…*');
    timer = setInterval(updateLabel, 200);
    try {
      await handle({
        editor, question, why: false, signal: turn.signal,
        onActivity: label => {
          if (turn.signal.aborted) return;
          phase = label || 'Thinking';
          updateLabel();
          if (!answer) draw(`*${phase}…*`);
        },
        onToolUpdate: update => {
          if (turn.signal.aborted) return;
          if (update?.title && update.status !== 'completed') {
            phase = update.title;
            updateLabel();
            if (!answer) draw(`*${phase}…*`);
          }
        },
        onText: text => { answer += text; draw(answer); },
      });
      cleanup();
      if (!turn.signal.aborted) { thread.label = 'Plasma'; if (!answer) draw('Done.'); }
    } catch (e) {
      cleanup();
      if (!turn.signal.aborted) { thread.label = 'Plasma'; draw(answer || (e.name === 'AbortError' ? 'Stopped.' : e.message)); }
    }
  }
  ctx.subscriptions.push(comments, commands.registerCommand('plasma.inline', ask), commands.registerCommand('plasma.dismissInline', close), { dispose: () => { for (const thread of threads.keys()) close(thread); } });
}
module.exports = { registerInline };
