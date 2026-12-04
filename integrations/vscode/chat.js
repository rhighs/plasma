'use strict';

const participantId = 'plasma.pair';
const whyPrompt = 'Explain why this code behaves this way. Find the strongest supporting code or test and reveal the relevant lines beside me.';

function recentHistory(vscode, turns, root) {
  const messages = [];
  for (let i = turns.length - 1; i > 0 && messages.length < 8; i--) {
    const reply = turns[i], ask = turns[i - 1];
    if (!(reply instanceof vscode.ChatResponseTurn) || !(ask instanceof vscode.ChatRequestTurn) ||
        reply.participant !== participantId || ask.participant !== participantId || reply.result.metadata?.root !== root || reply.result.errorDetails) continue;
    const user = (ask.prompt.trim() || (ask.command === 'why' ? whyPrompt : '')).slice(0, 1000);
    let answer = '';
    for (const part of reply.response) {
      if (part instanceof vscode.ChatResponseMarkdownPart) answer += part.value.value.slice(0, 2000 - answer.length);
      if (answer.length === 2000) break;
    }
    if (user && answer.trim()) messages.unshift({ role: 'user', content: user }, { role: 'assistant', content: answer });
    i--;
  }
  return messages;
}

function registerChat(vscode, ctx, handle, settings) {
  const { window, workspace, commands } = vscode;
  const folderFor = editor => editor && !editor.document.isClosed && editor.document.uri.scheme === 'file' && workspace.getWorkspaceFolder(editor.document.uri);
  let lastSource;
  function remember(editor) {
    if (editor?.document.uri.scheme === 'file') lastSource = editor;
  }
  remember(window.activeTextEditor);
  ctx.subscriptions.push(window.onDidChangeActiveTextEditor(remember));

  const participant = vscode.chat.createChatParticipant(participantId, async (request, context, stream, token) => {
    if (token.isCancellationRequested) return {};
    const controller = new AbortController();
    const listener = token.onCancellationRequested(() => controller.abort());
    try {
      if (request.command === 'actions') {
        stream.markdown('Ask about the selected code, use `/why` to find evidence, or use `/settings` to choose a model and reasoning effort.');
        stream.button({ command: 'plasma.actions', title: 'Open Plasma Actions' });
        return {};
      }
      const active = window.activeTextEditor;
      let editor = active?.document.uri.scheme === 'file' ? active : lastSource;
      if (!editor && !active) {
        const visible = window.visibleTextEditors.filter(folderFor);
        if (visible.length === 1) editor = visible[0];
      }
      if (!workspace.isTrusted) return { errorDetails: { message: 'Trust this workspace before using Plasma.' } };
      if (request.command === 'settings') {
        stream.progress('Opening Plasma settings');
        await settings(editor?.document.isClosed ? undefined : editor);
        return {};
      }
      const folder = folderFor(editor);
      if (folder?.uri?.scheme !== 'file') return { errorDetails: { message: 'Open a source file in a local project first.' } };
      const why = request.command === 'why';
      const prompt = request.prompt.trim();
      if (!prompt && !why) {
        stream.markdown('Select code in your project and ask a question, or use `/why` to find supporting evidence.');
        return {};
      }
      const root = folder.uri.fsPath;
      await handle({ editor, question: prompt || whyPrompt, why, signal: controller.signal, history: recentHistory(vscode, context.history, root),
        onText: text => { if (!controller.signal.aborted) stream.markdown(text); },
        onActivity: label => { if (!controller.signal.aborted) stream.progress(label); },
      });
      return controller.signal.aborted ? {} : { metadata: { root } };
    } catch (e) {
      return controller.signal.aborted || e?.name === 'AbortError' ? {} : { errorDetails: { message: e?.message || String(e) } };
    } finally { controller.abort(); listener.dispose(); }
  });
  participant.followupProvider = { provideFollowups: result => result.metadata?.root ? [
    { prompt: 'Show me the test that covers this behavior.', command: 'why', label: 'Show the test' },
    { prompt: 'What edge cases does the selected code need to handle?', label: 'Check edge cases' },
  ] : [] };
  ctx.subscriptions.push(participant);
}

module.exports = { registerChat };
