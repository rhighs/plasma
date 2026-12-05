'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { confineRelativeFile, revealPulse } = require('./editor');

const CLIENT = fs.readFileSync(path.join(__dirname, 'client.js'), 'utf8');
const STYLE = `
:root{color-scheme:light dark;--ease-out:cubic-bezier(0.23,1,0.32,1);--ease-in-out:cubic-bezier(0.77,0,0.175,1);--dur-press:140ms;--dur-fast:160ms;--dur-ui:180ms;--dur-reveal:210ms;--r-sm:4px;--r-md:6px;--r-pill:999px}
*{box-sizing:border-box}
body{margin:0;font:13px/1.55 var(--vscode-font-family);color:var(--vscode-foreground);background:var(--vscode-sideBar-background);display:flex;flex-direction:column;height:100vh;overflow:hidden}
#top{position:relative;display:flex;gap:6px;align-items:center;padding:7px 10px;border-bottom:1px solid var(--vscode-panel-border);flex-shrink:0}
#status-wrap{display:flex;align-items:center;gap:6px;flex:1;min-width:0}
#dot{width:7px;height:7px;border-radius:50%;flex-shrink:0;background:var(--vscode-descriptionForeground);opacity:.45;transition:background-color var(--dur-ui) ease,opacity var(--dur-ui) ease}
body[data-running="true"] #dot{background:var(--vscode-progressBar-background,var(--vscode-button-background));opacity:1;animation:pulse 1.8s var(--ease-in-out) infinite}
body[data-error="true"]:not([data-running="true"]) #dot{background:var(--vscode-errorForeground);opacity:1}
#status{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px;font-weight:500}
#elapsed{font-size:11px;font-variant-numeric:tabular-nums;color:var(--vscode-descriptionForeground);flex-shrink:0}
#usage{display:inline-flex;align-items:center;gap:5px;padding:2px 6px;border-radius:var(--r-pill);background:var(--vscode-input-background);border:1px solid var(--vscode-panel-border);font-size:10.5px;font-variant-numeric:tabular-nums;color:var(--vscode-descriptionForeground);flex-shrink:0}
#usage[hidden]{display:none}
#usage-track{width:28px;height:4px;border-radius:var(--r-pill);background:var(--vscode-panel-border);overflow:hidden;position:relative}
#usage-fill{display:block;width:100%;height:100%;border-radius:var(--r-pill);background:var(--vscode-progressBar-background,var(--vscode-button-background));transform-origin:left center;transform:scaleX(0);transition:transform var(--dur-reveal) var(--ease-out),background-color var(--dur-ui) ease}
#usage[data-level="warn"] #usage-fill{background:var(--vscode-editorWarning-foreground)}
#usage[data-level="high"] #usage-fill{background:var(--vscode-errorForeground)}
#progress{position:absolute;left:0;right:0;bottom:-1px;height:2px;overflow:hidden;pointer-events:none;opacity:0;transition:opacity var(--dur-ui) var(--ease-out)}
body[data-running="true"] #progress{opacity:1}
#progress-bar{width:32%;height:100%;background:var(--vscode-progressBar-background,var(--vscode-button-background));transform:translateX(-110%)}
body[data-running="true"] #progress-bar{animation:sweep 1.35s linear infinite}
#tools{display:flex;gap:6px;align-items:center;flex-wrap:wrap;padding:6px 10px;border-bottom:1px solid var(--vscode-panel-border);font-size:11.5px;flex-shrink:0}
button{background:var(--vscode-button-secondaryBackground);color:var(--vscode-button-secondaryForeground);border:1px solid transparent;border-radius:var(--r-sm);padding:3px 8px;font:inherit;line-height:1.35;cursor:pointer;transition:transform var(--dur-press) var(--ease-out),background-color var(--dur-fast) ease,border-color var(--dur-fast) ease,color var(--dur-fast) ease,opacity var(--dur-fast) ease}
button:active:not(:disabled){transform:scale(0.97)}
button:focus-visible{outline:1px solid var(--vscode-focusBorder);outline-offset:1px}
button:disabled{opacity:.45;cursor:default}
button.primary{background:var(--vscode-button-background);color:var(--vscode-button-foreground)}
button.ghost{background:transparent;color:var(--vscode-foreground);border-color:var(--vscode-panel-border)}
#stop{background:var(--vscode-inputValidation-errorBackground,transparent);color:var(--vscode-errorForeground);border-color:var(--vscode-inputValidation-errorBorder,var(--vscode-errorForeground));font-weight:500}
#modes{position:relative;display:grid;grid-template-columns:repeat(3,1fr);padding:2px;border:1px solid var(--vscode-panel-border);border-radius:var(--r-md);background:var(--vscode-input-background);flex-shrink:0}
.mode-pill{position:absolute;top:2px;bottom:2px;left:2px;width:calc((100% - 4px) / 3);border-radius:var(--r-sm);background:var(--vscode-button-background);transition:transform var(--dur-ui) var(--ease-out);pointer-events:none}
#modes button{position:relative;z-index:1;border:0;border-radius:var(--r-sm);background:transparent;color:var(--vscode-descriptionForeground);padding:2px 9px;font-size:11.5px;text-transform:capitalize}
#modes button.on{color:var(--vscode-button-foreground);font-weight:500}
#model{max-width:170px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;border-radius:var(--r-pill);padding:2px 9px;background:var(--vscode-input-background);color:var(--vscode-foreground);border-color:var(--vscode-panel-border)}
#attach,#actions{padding:2px 8px;background:transparent;color:var(--vscode-descriptionForeground);border-color:var(--vscode-panel-border)}
#log-wrap{flex:1;min-height:0;position:relative;display:flex;flex-direction:column}
#log{flex:1;overflow-y:auto;padding:12px 12px 24px}
#jump{position:absolute;left:50%;bottom:10px;z-index:5;padding:4px 11px;border-radius:var(--r-pill);font-size:11.5px;font-weight:500;background:var(--vscode-button-background);color:var(--vscode-button-foreground);box-shadow:0 3px 12px rgba(0,0,0,.28);opacity:0;transform:translate(-50%,6px) scale(0.97);pointer-events:none;transition:opacity var(--dur-ui) var(--ease-out),transform var(--dur-ui) var(--ease-out)}
#jump[data-visible="true"]{opacity:1;transform:translate(-50%,0) scale(1);pointer-events:auto}
.empty{display:flex;flex-direction:column;align-items:flex-start;gap:10px;padding:18px 6px 8px;max-width:420px}
.empty-head{display:flex;align-items:center;gap:8px}
.empty-icon{width:20px;height:20px;color:var(--vscode-textLink-foreground);flex-shrink:0}
.empty-title{font-size:14px;font-weight:600;letter-spacing:-.01em}
.empty-sub{font-size:12px;color:var(--vscode-descriptionForeground);margin:-4px 0 2px}
.empty-note{font-size:11.5px;color:var(--vscode-descriptionForeground);margin-top:2px}
.starters{display:flex;flex-wrap:wrap;gap:6px}
.starter{padding:5px 10px;border-radius:var(--r-pill);font-size:12px;background:var(--vscode-input-background);color:var(--vscode-foreground);border:1px solid var(--vscode-panel-border)}
.turn{margin:0 0 14px}
.who{display:flex;align-items:center;justify-content:space-between;font-size:10.5px;text-transform:uppercase;letter-spacing:.06em;color:var(--vscode-descriptionForeground);margin-bottom:4px}
.who-meta{text-transform:none;letter-spacing:0;font-variant-numeric:tabular-nums;opacity:.8}
.you .body{background:var(--vscode-input-background);border:1px solid var(--vscode-panel-border);border-radius:var(--r-md);padding:7px 10px;white-space:pre-wrap;word-break:break-word}
.plasma .body>:first-child{margin-top:0}
.plasma .body>:last-child{margin-bottom:0}
.thought,.tools-rail{margin:0 0 8px;border:1px solid var(--vscode-panel-border);border-radius:var(--r-md);background:var(--vscode-input-background);overflow:hidden}
.thought summary,.tools-rail summary{display:flex;align-items:center;gap:6px;padding:5px 8px;font-size:11.5px;color:var(--vscode-descriptionForeground);cursor:pointer;list-style:none;user-select:none}
.thought summary::-webkit-details-marker,.tools-rail summary::-webkit-details-marker{display:none}
.chev{display:inline-block;font-size:10px;transition:transform var(--dur-fast) var(--ease-out);flex-shrink:0}
details[open]>summary .chev{transform:rotate(90deg)}
.thought-label[data-live="true"]{color:var(--vscode-foreground);animation:shimmer 1.6s var(--ease-in-out) infinite}
.thought-body{padding:0 9px 8px;font-size:11.5px;line-height:1.5;color:var(--vscode-descriptionForeground);white-space:pre-wrap;word-break:break-word;max-height:190px;overflow-y:auto;border-top:1px solid var(--vscode-panel-border);padding-top:6px}
.tools-summary{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;min-width:0}
.tools-list{display:flex;flex-direction:column;gap:2px;padding:4px 6px 6px;border-top:1px solid var(--vscode-panel-border)}
.tool-row{display:flex;align-items:center;gap:6px;padding:2px 4px;border-radius:var(--r-sm);font-size:11.5px;min-width:0}
.tool-icon{width:13px;height:13px;display:inline-flex;align-items:center;justify-content:center;flex-shrink:0;font-size:11px;font-weight:700}
.tool-spin{width:10px;height:10px;border-radius:50%;border:1.5px solid var(--vscode-panel-border);border-top-color:var(--vscode-progressBar-background,var(--vscode-button-background));animation:spin .75s linear infinite}
.tool-ok{color:var(--vscode-testing-iconPassed,var(--vscode-charts-green,#4caf50))}
.tool-err{color:var(--vscode-errorForeground)}
.tool-title{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tool-badge{font-size:10px;padding:0 5px;border-radius:var(--r-pill);border:1px solid var(--vscode-panel-border);color:var(--vscode-descriptionForeground);flex-shrink:0}
.tool-loc{background:transparent;border:0;padding:1px 5px;border-radius:var(--r-sm);font-size:11px;font-family:var(--vscode-editor-font-family);color:var(--vscode-textLink-foreground);flex-shrink:0;max-width:140px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.acts{display:flex;gap:10px;margin-top:5px;font-size:11px;opacity:0;transition:opacity var(--dur-fast) ease}
.acts:focus-within{opacity:1}
.acts button{background:transparent;border:0;padding:0;color:var(--vscode-descriptionForeground)}
.acts button.copied,.code-copy.copied{color:var(--vscode-testing-iconPassed,var(--vscode-charts-green,#4caf50))}
.code-wrap{margin:8px 0;border:1px solid var(--vscode-panel-border);border-radius:var(--r-md);overflow:hidden;background:var(--vscode-textCodeBlock-background)}
.code-head{display:flex;align-items:center;justify-content:space-between;padding:4px 8px;border-bottom:1px solid var(--vscode-panel-border);font-size:11px;color:var(--vscode-descriptionForeground)}
.code-lang{font-family:var(--vscode-editor-font-family);text-transform:lowercase}
.code-copy{background:transparent;border:0;padding:1px 6px;font-size:11px;color:var(--vscode-descriptionForeground)}
pre{margin:0;padding:8px 10px;overflow-x:auto;background:transparent}
code{font-family:var(--vscode-editor-font-family);font-size:12px}
:not(pre)>code{background:var(--vscode-textCodeBlock-background);padding:1px 4px;border-radius:3px}
.file-ref{display:inline;background:transparent;border:0;padding:0;margin:0;color:var(--vscode-textLink-foreground);cursor:pointer;font:inherit}
.file-ref code{color:var(--vscode-textLink-foreground);text-decoration:underline;text-decoration-style:dotted;text-underline-offset:2px}
blockquote{margin:6px 0;padding:2px 0 2px 10px;border-left:2px solid var(--vscode-textLink-foreground);color:var(--vscode-descriptionForeground)}
hr{border:0;border-top:1px solid var(--vscode-panel-border);margin:10px 0}
a{color:var(--vscode-textLink-foreground)}
h1,h2,h3{font-size:1em;margin:.7em 0 .35em;font-weight:600}
h1{font-size:1.2em}
h2{font-size:1.08em}
p{margin:.45em 0}
ul,ol{margin:.35em 0;padding-left:1.4em}
li{margin:.15em 0}
.err{color:var(--vscode-errorForeground)}
.note{font-size:11.5px;color:var(--vscode-descriptionForeground);margin:6px 0}
.notice{margin:8px 0;padding:6px 9px;border-radius:var(--r-md);border:1px solid var(--vscode-panel-border);border-left:2px solid var(--vscode-editorInfo-foreground);background:var(--vscode-input-background);font-size:12px}
.notice[data-severity="warning"]{border-left-color:var(--vscode-editorWarning-foreground)}
.notice[data-severity="error"]{border-left-color:var(--vscode-errorForeground)}
.notice-title{font-weight:500}
.notice-desc{font-size:11.5px;color:var(--vscode-descriptionForeground);margin-top:2px}
#plan{border-top:1px solid var(--vscode-panel-border);background:var(--vscode-input-background);padding:6px 10px;flex-shrink:0}
#plan[hidden]{display:none}
#plan-head{display:flex;align-items:center;gap:6px;font-size:11.5px;font-weight:500}
#plan-count{font-size:11px;font-variant-numeric:tabular-nums;color:var(--vscode-descriptionForeground);margin-right:auto}
#plan-toggle{background:transparent;border:0;padding:0 4px;color:var(--vscode-descriptionForeground);font-size:11px}
#plan-list{display:flex;flex-direction:column;gap:3px;margin-top:5px;max-height:110px;overflow-y:auto}
#plan[data-collapsed="true"] #plan-list{display:none}
.plan-item{display:flex;align-items:flex-start;gap:6px;font-size:11.5px;line-height:1.4}
.plan-mark{width:12px;flex-shrink:0;text-align:center;font-weight:700}
.plan-item[data-status="completed"]{color:var(--vscode-descriptionForeground);text-decoration:line-through}
.plan-item[data-status="completed"] .plan-mark{color:var(--vscode-testing-iconPassed,var(--vscode-charts-green,#4caf50));text-decoration:none}
.plan-item[data-status="in_progress"] .plan-mark{color:var(--vscode-progressBar-background,var(--vscode-button-background))}
.plan-item[data-status="cancelled"]{color:var(--vscode-descriptionForeground);opacity:.65;text-decoration:line-through}
#context-bar{display:flex;gap:6px;align-items:center;flex-wrap:wrap;padding:6px 10px 0;flex-shrink:0}
#context-bar[hidden]{display:none}
#ctx-pill{display:inline-flex;align-items:center;gap:6px;padding:2px 8px;border-radius:var(--r-pill);border:1px solid var(--vscode-panel-border);background:var(--vscode-input-background);color:var(--vscode-foreground);font-size:11px;font-family:var(--vscode-editor-font-family);max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#ctx-pill[hidden]{display:none}
.ctx-dot{width:6px;height:6px;border-radius:50%;flex-shrink:0;background:var(--vscode-descriptionForeground);opacity:.55}
#ctx-pill[data-selected="true"] .ctx-dot{background:var(--vscode-textLink-foreground);opacity:1}
#chips{display:inline-flex;gap:5px;flex-wrap:wrap}
#chips:empty{display:none}
.chip{display:inline-flex;gap:5px;align-items:center;border:1px solid var(--vscode-panel-border);border-radius:var(--r-pill);padding:2px 8px;font-size:11px;background:var(--vscode-input-background)}
.chip b{font-weight:500}
.chip button{background:transparent;border:0;padding:0 2px;opacity:.7;line-height:1}
#compose{padding:7px 10px 8px;position:relative;flex-shrink:0}
#input-wrap{display:flex;align-items:flex-end;gap:6px;background:var(--vscode-input-background);border:1px solid var(--vscode-input-border,var(--vscode-panel-border));border-radius:var(--r-md);padding:4px 5px 4px 8px;transition:border-color var(--dur-fast) ease}
#input-wrap:focus-within{border-color:var(--vscode-focusBorder)}
textarea{flex:1;min-width:0;border:0;background:transparent;color:var(--vscode-input-foreground);resize:none;min-height:24px;max-height:168px;padding:3px 0;font:inherit;line-height:1.45;outline:none;overflow-y:auto}
#send-btn{width:24px;height:24px;padding:0;border-radius:var(--r-sm);display:inline-flex;align-items:center;justify-content:center;font-size:13px;font-weight:600;flex-shrink:0}
#hint{font-size:10.5px;color:var(--vscode-descriptionForeground);opacity:.75;margin-top:4px;display:flex;gap:10px;flex-wrap:wrap}
#menu{position:absolute;left:10px;right:10px;bottom:calc(100% - 2px);background:var(--vscode-editorSuggestWidget-background,var(--vscode-input-background));border:1px solid var(--vscode-editorSuggestWidget-border,var(--vscode-panel-border));border-radius:var(--r-md);overflow:hidden;box-shadow:0 -6px 18px rgba(0,0,0,.28);transform-origin:bottom left;opacity:0;transform:translateY(4px) scale(0.97);pointer-events:none;transition:opacity var(--dur-fast) var(--ease-out),transform var(--dur-fast) var(--ease-out);z-index:10}
#menu[data-open="true"]{opacity:1;transform:translateY(0) scale(1);pointer-events:auto}
#menu button{display:flex;justify-content:space-between;gap:10px;width:100%;text-align:left;border:0;border-radius:0;padding:5px 9px;background:transparent;color:var(--vscode-foreground);transition:none}
#menu button:active:not(:disabled){transform:none}
#menu button.sel{background:var(--vscode-editorSuggestWidget-selectedBackground,var(--vscode-list-activeSelectionBackground));color:var(--vscode-editorSuggestWidget-selectedForeground,var(--vscode-list-activeSelectionForeground))}
#menu em{font-style:normal;font-weight:500;font-family:var(--vscode-editor-font-family)}
#menu span{opacity:.75;font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
@keyframes pulse{0%,100%{opacity:.55;transform:scale(0.94)}50%{opacity:1;transform:scale(1.06)}}
@keyframes sweep{0%{transform:translateX(-110%)}100%{transform:translateX(350%)}}
@keyframes spin{to{transform:rotate(360deg)}}
@keyframes shimmer{0%,100%{opacity:.6}50%{opacity:1}}
@media (hover:hover) and (pointer:fine){
  button:hover:not(:disabled){background:var(--vscode-button-secondaryHoverBackground)}
  button.primary:hover:not(:disabled){background:var(--vscode-button-hoverBackground,var(--vscode-button-background))}
  #modes button:hover:not(:disabled){background:transparent;color:var(--vscode-foreground)}
  #modes button.on:hover:not(:disabled){color:var(--vscode-button-foreground)}
  .starter:hover:not(:disabled),#ctx-pill:hover:not(:disabled),#model:hover:not(:disabled){border-color:var(--vscode-focusBorder);background:var(--vscode-list-hoverBackground,var(--vscode-input-background))}
  #attach:hover:not(:disabled),#actions:hover:not(:disabled){color:var(--vscode-foreground);background:var(--vscode-list-hoverBackground,var(--vscode-button-secondaryHoverBackground))}
  .turn:hover .acts{opacity:1}
  .acts button:hover:not(:disabled),.code-copy:hover:not(:disabled){background:transparent;color:var(--vscode-foreground)}
  .tool-loc:hover:not(:disabled){background:var(--vscode-list-hoverBackground,transparent);text-decoration:underline}
  .file-ref:hover:not(:disabled){background:transparent}
  .chip button:hover:not(:disabled){background:transparent;opacity:1}
  #stop:hover:not(:disabled){background:var(--vscode-inputValidation-errorBackground,rgba(255,80,80,.15))}
  #menu button:hover:not(.sel){background:var(--vscode-list-hoverBackground,transparent)}
}
@media (prefers-reduced-motion:reduce){
  body[data-running="true"] #dot,.thought-label[data-live="true"],.tool-spin{animation:none}
  body[data-running="true"] #progress-bar{animation:none;width:100%;transform:none;opacity:.55}
  .mode-pill,#menu,#jump,.chev,button{transition:opacity var(--dur-fast) ease,background-color var(--dur-fast) ease,border-color var(--dur-fast) ease,color var(--dur-fast) ease}
  button:active:not(:disabled){transform:none}
  #menu{transform:none}
  #menu[data-open="true"]{transform:none}
  #jump{transform:translateX(-50%)}
  #jump[data-visible="true"]{transform:translateX(-50%)}
}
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
  ['edit', 'Suggest a patch in the reply'],
  ['explore', 'Trace evidence; never edit'],
];
const MAX_TURNS = 40, MAX_ATTACH = 3, MAX_ATTACH_CHARS = 20000;

function relativeLocations(rootPath, locations) {
  if (!Array.isArray(locations) || !rootPath) return [];
  let realRoot = rootPath;
  try { realRoot = fs.realpathSync(rootPath); } catch {}
  const out = [];
  for (const loc of locations) {
    if (typeof loc?.path !== 'string' || !loc.path) continue;
    const candidate = path.isAbsolute(loc.path) ? path.resolve(loc.path) : path.resolve(rootPath, loc.path);
    let rel = path.relative(rootPath, candidate);
    if (rel === '..' || rel.startsWith('..' + path.sep) || path.isAbsolute(rel)) {
      rel = path.relative(realRoot, candidate);
    }
    if (!rel || rel === '..' || rel.startsWith('..' + path.sep) || path.isAbsolute(rel)) continue;
    out.push({ path: rel.split(path.sep).join('/'), line: loc.line });
  }
  return out;
}

function registerPanel(vscode, ctx, handle, settings, getEditor, describe, options = {}) {
  const { window, workspace } = vscode;
  let panel, view, running, mode = 'ask', statusText = 'Ready', info = { model: '', effort: '' };
  let turns = [], activeContext = null, contextKey = '', usage = null, plan = [], startedAt = 0, hasError = false;
  const attached = [];
  const webview = () => view?.webview || panel?.webview;
  const post = message => { try { webview()?.postMessage(message); } catch {} };

  try {
    const saved = ctx.workspaceState?.get?.('plasma.turns');
    if (Array.isArray(saved)) turns = saved.filter(turn => turn && typeof turn.content === 'string' && (turn.role === 'user' || turn.role === 'assistant')).slice(-MAX_TURNS);
    const savedMode = ctx.workspaceState?.get?.('plasma.mode');
    if (MODES.includes(savedMode)) mode = savedMode;
  } catch {}
  const save = () => { try { ctx.workspaceState?.update?.('plasma.turns', turns.slice(-MAX_TURNS)); ctx.workspaceState?.update?.('plasma.mode', mode); } catch {} };

  function computeContext() {
    if (typeof options.getContext === 'function') return options.getContext();
    const editor = getEditor?.();
    if (!editor || editor.document?.isClosed || editor.document?.uri?.scheme !== 'file') return null;
    const folder = workspace.getWorkspaceFolder?.(editor.document.uri);
    if (!folder) return null;
    const file = workspace.asRelativePath?.(editor.document.uri, false) || path.basename(editor.document.uri.fsPath || '');
    const sel = editor.selection;
    const startLine = (sel?.start?.line ?? 0) + 1;
    let endLine = (sel?.end?.line ?? sel?.start?.line ?? 0) + 1;
    const selected = Boolean(sel && !sel.isEmpty);
    if (selected && sel.end?.character === 0 && endLine > startLine) endLine -= 1;
    return { file, startLine, endLine, selected };
  }

  function setContext(next) {
    const normalized = next && typeof next.file === 'string' && next.file ? next : null;
    const key = normalized ? `${normalized.file}|${normalized.startLine}|${normalized.endLine}|${normalized.selected ? 1 : 0}` : '';
    if (key === contextKey) return;
    contextKey = key;
    activeContext = normalized;
    post({ type: 'context', context: activeContext });
  }

  function snapshot() {
    return {
      type: 'state', running: !!running, status: statusText, mode, info, hasError, startedAt,
      context: activeContext || computeContext(),
      usage,
      plan,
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

  async function openFile(rawPath, line, endLine) {
    if (workspace.isTrusted === false) return note('Trust this workspace before opening files.');
    const editor = getEditor?.();
    const folder = (editor?.document?.uri && workspace.getWorkspaceFolder?.(editor.document.uri)) || workspace.workspaceFolders?.[0];
    if (!folder || folder.uri?.scheme !== 'file') return note('Open a file in a trusted local project first.');
    let target;
    try {
      target = await confineRelativeFile(folder, rawPath);
    } catch {
      return note('Could not open file outside this project.');
    }
    const doc = await workspace.openTextDocument(vscode.Uri.file(target.real));
    const maxLine = Math.max(1, doc.lineCount || 1);
    const startNum = Number.isSafeInteger(line) && line > 0 ? Math.min(line, maxLine) : 1;
    const endNum = Number.isSafeInteger(endLine) && endLine >= startNum ? Math.min(endLine, maxLine) : startNum;
    const shown = await window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preserveFocus: false });
    if (vscode.Position && vscode.Range && shown) {
      const startPos = new vscode.Position(startNum - 1, 0);
      const endLineObj = typeof doc.lineAt === 'function' ? doc.lineAt(endNum - 1) : null;
      const endPos = endLineObj?.range?.end || new vscode.Position(endNum - 1, 0);
      const range = new vscode.Range(startPos, endPos);
      if (vscode.Selection) shown.selection = new vscode.Selection(startPos, endPos);
      shown.revealRange?.(range, vscode.TextEditorRevealType?.InCenterIfOutsideViewport);
      revealPulse(vscode, shown, range);
    }
  }

  function send(text) {
    if (running) return note('Stop the current reply first.');
    const editor = getEditor();
    const folder = editor && workspace.getWorkspaceFolder(editor.document.uri);
    if (!editor || editor.document.uri.scheme !== 'file' || !folder) {
      return note('Open a file in a trusted local project first.');
    }
    const rootPath = folder.uri.fsPath;
    const controller = running = new AbortController();
    const history = historyFor();
    turns.push({ role: 'user', content: text });
    save();
    post({ type: 'user', text });
    hasError = false;
    startedAt = Date.now();
    statusText = mode === 'explore' ? 'Exploring' : mode === 'edit' ? 'Pairing' : 'Thinking';
    sync();
    let assistant, settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      if (running === controller) running = undefined;
      startedAt = 0;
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
        editor, question: text, why: mode === 'explore', suggestEdit: mode === 'edit',
        attachments: attached.map(item => ({ path: item.path, text: item.text })),
        signal: controller.signal, history, onText,
        onActivity: label => { if (!controller.signal.aborted) { statusText = label; sync(); } },
        onThought: thought => { if (!controller.signal.aborted) post({ type: 'thought', text: thought }); },
        onToolUpdate: update => {
          if (controller.signal.aborted || !update) return;
          post({
            type: 'tool',
            tool: {
              id: update.toolCallId,
              title: update.title,
              name: update.name,
              kind: update.kind,
              status: update.status,
              locations: relativeLocations(rootPath, update.locations),
              hasDiff: !!update.hasDiff,
            },
          });
        },
        onPlan: entries => {
          if (controller.signal.aborted) return;
          plan = Array.isArray(entries) ? entries : [];
          post({ type: 'plan', entries: plan });
        },
        onUsage: nextUsage => {
          if (controller.signal.aborted) return;
          usage = nextUsage || null;
          post({ type: 'usage', usage });
        },
        onCompaction: state => {
          if (controller.signal.aborted) return;
          post({ type: 'compaction', status: state });
        },
        onNotice: notice => {
          if (controller.signal.aborted) return;
          post({ type: 'notice', notice });
        },
        onConfig: () => { void describeInfo(); },
      }));
    } catch (e) { work = Promise.reject(e); }
    work.then(() => { post({ type: controller.signal.aborted ? 'stopped' : 'done' }); })
      .catch(e => {
        const cancelled = controller.signal.aborted || e.name === 'AbortError';
        if (!cancelled) hasError = true;
        post({ type: 'error', text: cancelled ? 'Stopped.' : (e.message || String(e)) });
      })
      .finally(finish);
  }

  function reset(text) {
    running?.abort();
    running = undefined;
    startedAt = 0;
    statusText = 'Ready';
    turns = [];
    plan = [];
    usage = null;
    hasError = false;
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
    options.onModeChange?.(mode);
    note(next === 'edit' ? 'Edit mode: Plasma suggests changes in the reply for you to apply.'
      : next === 'explore' ? 'Explore mode: Plasma cites supporting paths and lines.'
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
<div id="top"><div id="status-wrap"><span id="dot"></span><span id="status">Ready</span><span id="elapsed" hidden></span></div><div id="usage" hidden><span id="usage-track"><span id="usage-fill"></span></span><span id="usage-pct"></span></div><button id="new" type="button" title="Start a new conversation">New</button><button id="stop" type="button" title="Stop current reply (Esc)" hidden>Stop</button><div id="progress" aria-hidden="true"><div id="progress-bar"></div></div></div>
<div id="tools"><div id="modes" role="group" aria-label="Mode"><div class="mode-pill" aria-hidden="true"></div></div><button id="model" type="button" title="Model and reasoning effort">Model</button><button id="attach" type="button" title="Attach a project file">Attach</button><button id="actions" type="button" title="Open Plasma actions">Actions</button></div>
<div id="log-wrap"><div id="log" role="log" aria-live="polite"></div><button id="jump" type="button" aria-label="Jump to bottom">↓ Latest</button></div>
<div id="plan" hidden><div id="plan-head"><span id="plan-title">Plan</span><span id="plan-count"></span><button id="plan-toggle" type="button" aria-expanded="true">▾</button></div><div id="plan-list"></div></div>
<div id="context-bar" hidden><button id="ctx-pill" type="button" hidden title="Active editor context (click to reveal)"></button><div id="chips"></div></div>
<div id="compose"><div id="menu" role="listbox" data-open="false"></div>
<div id="input-wrap"><textarea id="input" rows="1" aria-label="Message Plasma" placeholder="Ask about this project… Type / for commands"></textarea><button id="send-btn" type="button" class="primary" title="Send (Enter)" aria-label="Send">↑</button></div>
<div id="hint"><span>Enter send</span><span>Shift+Enter newline</span><span>↑ history</span><span>Esc stop</span></div></div>
<script nonce="${nonce}">${CLIENT}</script></body></html>`;
  }

  async function onMessage(message) {
    switch (message?.type) {
      case 'ready':
        activeContext = computeContext();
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
      case 'openFile':
        return openFile(message.path, message.line, message.endLine);
      case 'openContext': {
        const current = activeContext || computeContext();
        if (current) return openFile(current.file, current.startLine, current.endLine);
        return undefined;
      }
      case 'copy':
        if (typeof message.text === 'string' && message.text.length <= 100000) {
          await vscode.env.clipboard.writeText(message.text);
          if (!message.silent) return note('Copied to the clipboard.');
        }
        return undefined;
      default: return undefined;
    }
  }

  function openPanel() {
    if (panel) return panel.reveal();
    panel = window.createWebviewPanel('plasma.chat', 'Plasma', { viewColumn: vscode.ViewColumn.Beside, preserveFocus: false },
      { enableScripts: true, retainContextWhenHidden: true });
    panel.webview.html = frame();
    panel.webview.onDidReceiveMessage(message => onMessage(message));
    panel.onDidDispose(() => {
      if (!view) { running?.abort(); running = undefined; }
      panel = undefined;
    });
  }

  const hasSidebar = typeof window.registerWebviewViewProvider === 'function';
  if (hasSidebar) {
    const provider = {
      resolveWebviewView(webviewView) {
        view = webviewView;
        view.webview.options = { enableScripts: true };
        view.webview.html = frame();
        view.webview.onDidReceiveMessage(message => onMessage(message));
        view.onDidDispose?.(() => {
          if (view === webviewView) {
            if (!panel) { running?.abort(); running = undefined; }
            view = undefined;
          }
        });
      },
    };
    ctx.subscriptions.push(window.registerWebviewViewProvider('plasma.chatView', provider, {
      webviewOptions: { retainContextWhenHidden: true },
    }));
  }

  function open() {
    if (view) {
      view.show?.(false);
      return;
    }
    if (hasSidebar && !panel && typeof vscode.commands?.executeCommand === 'function') {
      Promise.resolve(vscode.commands.executeCommand('plasma.chatView.focus')).catch(() => openPanel());
      return;
    }
    openPanel();
  }

  ctx.subscriptions.push({ dispose: () => { running?.abort(); panel?.dispose(); } });
  return {
    open, send, attach, detach, retry, reset, setMode,
    getMode: () => mode,
    setContext,
    refreshInfo: describeInfo,
    turns: () => turns,
  };
}

module.exports = { registerPanel, MODES, COMMANDS };
