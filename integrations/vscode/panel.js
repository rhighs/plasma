'use strict';
const fs = require('node:fs');
const path = require('node:path');

const CLIENT = fs.readFileSync(path.join(__dirname, 'client.js'), 'utf8');
const STYLE = `
:root{color-scheme:light dark}
body{margin:0;font:13px/1.5 var(--vscode-font-family);color:var(--vscode-foreground);background:var(--vscode-sideBar-background);display:flex;flex-direction:column;height:100vh}
#top{display:flex;gap:6px;align-items:center;padding:6px 10px;border-bottom:1px solid var(--vscode-panel-border)}
#status{flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px;opacity:.85}
#tools{display:flex;gap:6px;align-items:center;flex-wrap:wrap;padding:6px 10px;border-bottom:1px solid var(--vscode-panel-border);font-size:12px}
button{background:var(--vscode-button-secondaryBackground);color:var(--vscode-button-secondaryForeground);border:0;border-radius:3px;padding:3px 8px;font:inherit;cursor:pointer}
button:hover:not(:disabled){background:var(--vscode-button-secondaryHoverBackground)}
button:disabled{opacity:.5;cursor:default}
button.primary{background:var(--vscode-button-background);color:var(--vscode-button-foreground)}
#modes{display:flex;border:1px solid var(--vscode-panel-border);border-radius:3px;overflow:hidden}
#modes button{border-radius:0;background:transparent;padding:2px 8px}
#modes button.on{background:var(--vscode-button-background);color:var(--vscode-button-foreground)}
#chips{display:flex;gap:6px;flex-wrap:wrap;padding:0 10px 6px}
#chips:empty{display:none}
.chip{display:flex;gap:6px;align-items:center;border:1px solid var(--vscode-panel-border);border-radius:10px;padding:1px 8px;font-size:11px}
.chip b{font-weight:600}
.chip button{background:transparent;padding:0 2px;opacity:.7}
#log{flex:1;overflow-y:auto;padding:10px 12px 18px}
.turn{margin:0 0 12px}
.who{font-size:11px;text-transform:uppercase;letter-spacing:.06em;opacity:.6;margin-bottom:2px}
.you .body{background:var(--vscode-input-background);border-radius:4px;padding:6px 8px;white-space:pre-wrap}
.plasma .body>:first-child{margin-top:0}
.plasma .body>:last-child{margin-bottom:0}
.acts{display:flex;gap:8px;margin-top:4px;font-size:11px;opacity:0;transition:opacity .1s}
.turn:hover .acts,.acts:focus-within{opacity:.85}
.acts button{background:transparent;padding:0;text-decoration:underline;color:var(--vscode-textLink-foreground)}
pre{background:var(--vscode-textCodeBlock-background);padding:8px 10px;border-radius:4px;overflow-x:auto}
code{font-family:var(--vscode-editor-font-family);font-size:12px}
:not(pre)>code{background:var(--vscode-textCodeBlock-background);padding:1px 4px;border-radius:3px}
a{color:var(--vscode-textLink-foreground)}
h1,h2,h3{font-size:1em;margin:.6em 0 .3em}
h1{font-size:1.25em}
h2{font-size:1.1em}
ul,ol{margin:.3em 0;padding-left:1.4em}
.err{color:var(--vscode-errorForeground)}
.note{font-size:11px;opacity:.7}
#compose{border-top:1px solid var(--vscode-panel-border);padding:8px;position:relative}
textarea{width:100%;box-sizing:border-box;resize:vertical;min-height:2.6em;max-height:14em;background:var(--vscode-input-background);color:var(--vscode-input-foreground);border:1px solid var(--vscode-input-border,transparent);border-radius:3px;padding:6px;font:inherit}
#hint{font-size:11px;opacity:.6;margin-top:4px;display:flex;gap:10px;flex-wrap:wrap}
#menu{position:absolute;left:8px;right:8px;bottom:100%;margin-bottom:-6px;background:var(--vscode-editorSuggestWidget-background,var(--vscode-input-background));border:1px solid var(--vscode-editorSuggestWidget-border,var(--vscode-panel-border));border-radius:4px;overflow:hidden;box-shadow:0 -4px 12px rgba(0,0,0,.25)}
#menu:empty{display:none}
#menu button{display:flex;justify-content:space-between;gap:10px;width:100%;text-align:left;border-radius:0;padding:4px 8px}
#menu button.sel{background:var(--vscode-editorSuggestWidget-selectedBackground,var(--vscode-list-activeSelectionBackground));color:var(--vscode-editorSuggestWidget-selectedForeground,var(--vscode-list-activeSelectionForeground))}
#menu span{opacity:.7;font-size:11px}
`;

const MODES = ['ask', 'edit', 'explore'];
const COMMANDS = [
  ['new', 'Start a new conversation'],
  ['clear', 'Clear this conversation'],
  ['retry', 'Ask the last question again'],
  ['stop', 'Stop the current reply'],
  ['attach', 'Attach a project file as context'],
  ['detach', 'Remove attached files'],
  ['settings', 'Choose model and reasoning effort'],
  ['actions', 'Open the Plasma action menu'],
  ['ask', 'Answer questions; no edits'],
  ['edit', 'Allow reviewed edits'],
  ['explore', 'Trace evidence; never edit'],
];
const MAX_TURNS = 40, MAX_ATTACH = 3, MAX_ATTACH_CHARS = 20000;

function registerPanel(vscode, ctx, handle, settings, getEditor, describe) {
  const { window, workspace } = vscode;
  let panel, running, mode = 'ask', statusText = 'Ready', info = { model: '', effort: '' };
  let turns = [];
  const attached = [];
  const post = message => { try { panel?.webview.postMessage(message); } catch {} };

  try {
    const saved = ctx.workspaceState?.get?.('plasma.turns');
    if (Array.isArray(saved)) turns = saved.filter(turn => turn && typeof turn.content === 'string' && (turn.role === 'user' || turn.role === 'assistant')).slice(-MAX_TURNS);
    const savedMode = ctx.workspaceState?.get?.('plasma.mode');
    if (MODES.includes(savedMode)) mode = savedMode;
  } catch {}
  const save = () => { try { ctx.workspaceState?.update?.('plasma.turns', turns.slice(-MAX_TURNS)); ctx.workspaceState?.update?.('plasma.mode', mode); } catch {} };

  function snapshot() {
    return {
      type: 'state', running: !!running, status: statusText, mode, info,
      attached: attached.map(item => ({ path: item.path, note: item.note })),
      commands: COMMANDS,
    };
  }
  const sync = () => post(snapshot());
  function note(text) { post({ type: 'note', text }); }

  function historyFor() {
    return turns.filter(turn => turn.content).slice(-8).map(turn => turn.role === 'user'
      ? { role: 'user', content: turn.content.slice(0, 1000) }
      : { role: 'assistant', content: turn.content.slice(0, 2000) });
  }

  function send(text) {
    if (running) return note('Stop the current reply first.');
    const editor = getEditor();
    if (!editor || editor.document.uri.scheme !== 'file' || !workspace.getWorkspaceFolder(editor.document.uri)) {
      return note('Open a file in a trusted local project first.');
    }
    const controller = running = new AbortController();
    const history = historyFor();
    turns.push({ role: 'user', content: text });
    save();
    post({ type: 'user', text });
    statusText = mode === 'explore' ? 'Exploring' : mode === 'edit' ? 'Pairing' : 'Thinking';
    sync();
    let assistant, settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      if (running === controller) running = undefined;
      statusText = 'Ready';
      sync();
    };
    const onText = chunk => {
      if (controller.signal.aborted) return;
      if (!assistant) turns.push(assistant = { role: 'assistant', content: '' });
      assistant.content += chunk;
      save();
      post({ type: 'chunk', text: chunk });
    };
    let work;
    try {
      work = Promise.resolve(handle({
        editor, question: text, why: mode === 'explore', allowEdit: mode === 'edit',
        attachments: attached.map(item => ({ path: item.path, text: item.text })),
        signal: controller.signal, history, onText,
        onActivity: label => { if (!controller.signal.aborted) { statusText = label; sync(); } },
      }));
    } catch (e) { work = Promise.reject(e); }
    work.then(() => { post({ type: controller.signal.aborted ? 'stopped' : 'done' }); })
      .catch(e => post({ type: 'error', text: controller.signal.aborted || e.name === 'AbortError' ? 'Stopped.' : (e.message || String(e)) }))
      .finally(finish);
  }

  function reset(text) {
    turns = [];
    save();
    post({ type: 'restore', turns: [] });
    if (text) note(text);
    sync();
  }

  function retry() {
    if (running) return note('Stop the current reply first.');
    const index = turns.map(turn => turn.role).lastIndexOf('user');
    if (index < 0) return note('Nothing to retry yet.');
    const text = turns[index].content;
    turns = turns.slice(0, index);
    save();
    post({ type: 'restore', turns: turns.filter(turn => turn.content) });
    send(text);
  }

  function setMode(next) {
    if (!MODES.includes(next)) return;
    mode = next;
    save();
    note(next === 'edit' ? 'Edit mode: changes need your approval and are not saved.'
      : next === 'explore' ? 'Explore mode: Plasma may read and show code, never edit.'
        : 'Ask mode: answers only, no edits.');
    sync();
  }

  async function attach() {
    const editor = getEditor();
    const folder = editor && workspace.getWorkspaceFolder(editor.document.uri);
    if (!folder) return note('Open a file in a trusted local project first.');
    if (attached.length >= MAX_ATTACH) return note(`At most ${MAX_ATTACH} attached files. Remove one first.`);
    const found = await workspace.findFiles(new vscode.RelativePattern(folder, '**/*'), '**/{node_modules,.git,target,dist,build}/**', 300);
    const items = found.map(uri => ({ label: workspace.asRelativePath(uri), uri }));
    if (!items.length) return note('No files found in this project.');
    const pick = await window.showQuickPick(items, { title: 'Attach a file as context', placeHolder: 'Type to filter project files', matchOnDescription: true });
    if (!pick) return;
    const relative = workspace.asRelativePath(pick.uri);
    if (attached.some(item => item.path === relative)) return note('That file is already attached.');
    let text = '';
    try {
      const bytes = await workspace.fs.readFile(pick.uri);
      text = Buffer.from(bytes).toString('utf8').slice(0, MAX_ATTACH_CHARS);
    } catch (e) { return note('Could not read that file: ' + e.message); }
    const lines = text ? text.split('\n').length : 0;
    attached.push({ path: relative, text, note: lines ? `${lines} lines` : 'empty' });
    note(`Attached ${relative}.`);
    sync();
  }

  function detach(target) {
    const index = target ? attached.findIndex(item => item.path === target) : -1;
    if (index >= 0) attached.splice(index, 1);
    else attached.length = 0;
    sync();
  }

  async function describeInfo() {
    if (!describe) return;
    try { info = await describe(getEditor()); } catch {}
    sync();
  }

  async function runCommand(raw) {
    const [name, ...rest] = raw.trim().replace(/^\//, '').split(/\s+/);
    const arg = rest.join(' ');
    switch ((name || '').toLowerCase()) {
      case 'new': return reset('Started a new conversation.');
      case 'clear': return reset('Conversation cleared.');
      case 'retry': return retry();
      case 'stop': return running?.abort();
      case 'attach': return attach();
      case 'detach': return detach(arg);
      case 'settings': case 'models': case 'model': case 'effort':
        await settings(getEditor());
        return describeInfo();
      case 'actions': return vscode.commands.executeCommand('plasma.actions');
      case 'ask': case 'edit': case 'explore': return setMode(name.toLowerCase());
      default: return send(raw.trim());
    }
  }

  function frame() {
    const nonce = [...Array(16)].map(() => Math.floor(Math.random() * 36).toString(36)).join('');
    return `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style nonce="${nonce}">${STYLE}</style></head><body>
<div id="top"><span id="status">Ready</span><button id="new" title="Start a new conversation">New</button><button id="stop" hidden>Stop</button></div>
<div id="tools"><div id="modes" role="group" aria-label="Mode"></div><button id="model" title="Model and reasoning effort">Model</button><button id="attach" title="Attach a project file">Attach</button><button id="actions">Actions</button></div>
<div id="chips"></div>
<div id="log" role="log" aria-live="polite"></div>
<div id="compose"><div id="menu" role="listbox"></div>
<textarea id="input" rows="2" aria-label="Message Plasma" placeholder="Ask about the code in this project. Type / for commands."></textarea>
<div id="hint"><span>Enter send</span><span>Shift+Enter newline</span><span>↑ history</span><span>Esc stop</span></div></div>
<script nonce="${nonce}">${CLIENT}</script></body></html>`;
  }

  async function onMessage(message) {
    switch (message?.type) {
      case 'ready':
        post({ type: 'restore', turns: turns.filter(turn => turn.content) });
        sync();
        return describeInfo();
      case 'send': {
        const text = typeof message.text === 'string' ? message.text.trim() : '';
        if (!text) return undefined;
        if (text.startsWith('/')) return runCommand(text.slice(0, 4000));
        return send(text.slice(0, 8000));
      }
      case 'stop': return running?.abort();
      case 'new': return reset('Started a new conversation.');
      case 'mode': return setMode(message.mode);
      case 'attach': return attach();
      case 'detach': return detach(message.path);
      case 'retry': return retry();
      case 'settings': await settings(getEditor()); return describeInfo();
      case 'actions': return vscode.commands.executeCommand('plasma.actions');
      case 'copy':
        if (typeof message.text === 'string' && message.text.length <= 100000) {
          await vscode.env.clipboard.writeText(message.text);
          return note('Copied to the clipboard.');
        }
        return undefined;
      default: return undefined;
    }
  }

  function open() {
    if (panel) return panel.reveal();
    panel = window.createWebviewPanel('plasma.chat', 'Plasma', { viewColumn: vscode.ViewColumn.Beside, preserveFocus: false },
      { enableScripts: true, retainContextWhenHidden: true });
    panel.webview.html = frame();
    panel.webview.onDidReceiveMessage(message => { return onMessage(message); });
    panel.onDidDispose(() => { running?.abort(); running = undefined; panel = undefined; });
  }

  ctx.subscriptions.push({ dispose: () => panel?.dispose() });
  return { open, send, attach, detach, retry, reset, setMode, turns: () => turns };
}

module.exports = { registerPanel, MODES, COMMANDS };
