'use strict';

const { executable } = require('./executable');
const { run } = require('./transport');

function modelChoices(options, current, allowed) {
  const byId = new Map(options.map(item => [item.value, item]));
  const ids = allowed.length ? allowed : [current, ...byId.keys()];
  return [...new Set(ids)].filter(id => byId.has(id)).slice(0, 4).map(id => byId.get(id));
}

let last = { model: '', effort: '' };

function remember(options) {
  const list = Array.isArray(options) ? options : [];
  let sawModel = false, sawEffort = false;
  for (const opt of list) {
    if (opt.configId === 'model') { last.model = opt.currentValue || ''; sawModel = true; }
    if (opt.configId === 'effort' || opt.configId === 'thought_level') { last.effort = opt.currentValue || ''; sawEffort = true; }
  }
  if (sawModel && !sawEffort) last.effort = '';
  return { ...last };
}

function describe() { return { ...last }; }

async function configure(vscode, editor, signal) {
  const { workspace, window } = vscode;
  if (!workspace.isTrusted) throw Error('Trust this workspace before configuring Plasma.');
  let folder;
  if (editor) {
    const uri = editor.document.uri;
    if (uri.scheme === 'file') folder = workspace.getWorkspaceFolder(uri);
  } else if (workspace.workspaceFolders?.length > 1) {
    folder = await window.showWorkspaceFolderPick({ placeHolder: 'Choose a workspace folder for Plasma' });
    if (!folder) return;
  } else folder = workspace.workspaceFolders?.[0];
  if (folder?.uri.scheme !== 'file') throw Error('Open a local workspace folder to configure Plasma.');
  const allowed = workspace.getConfiguration('plasmaPair', folder.uri).get('models', []);
  if (!Array.isArray(allowed)) throw Error('plasmaPair.models must be an array of model IDs.');
  await run({ root: folder.uri.fsPath, plasmaPath: executable(vscode, folder), signal, async configure(options, stopped) {
    remember(options);
    const token = new vscode.CancellationTokenSource();
    const cancel = () => token.cancel();
    stopped.addEventListener('abort', cancel, { once: true });
    try {
      const settings = options.map(opt => ({ label: opt.configId === 'model' ? 'Model' : 'Reasoning effort',
        description: opt.currentValue, configId: opt.configId, current: opt.currentValue,
        choices: opt.configId === 'model' ? modelChoices(opt.options, opt.currentValue, allowed) : opt.options }));
      if (!settings.length) {
        void window.showInformationMessage('Plasma did not offer model or reasoning effort settings for this workspace.');
        return;
      }
      const setting = await window.showQuickPick(settings, { title: 'Plasma settings', placeHolder: 'Choose a setting' }, token.token);
      if (!setting || stopped.aborted) return;
      if (!setting.choices.length) {
        const reason = setting.configId === 'model' && allowed.length ? 'No model in plasmaPair.models is available from Plasma.' : `Plasma offered no choices for ${setting.label}.`;
        void window.showInformationMessage(reason);
        return;
      }
      const items = setting.choices.map(({ name, value }) => ({ label: name || value, detail: name && value !== name ? value : undefined,
        description: value === setting.current ? 'Current' : undefined, value }));
      const choice = await window.showQuickPick(items, { title: `Plasma: ${setting.label}`, placeHolder: 'Choose a value' }, token.token);
      if (choice && choice.value !== setting.current) {
        if (setting.configId === 'model') last.model = choice.value;
        else last.effort = choice.value;
        return { configId: setting.configId, value: choice.value };
      }
    } finally { stopped.removeEventListener('abort', cancel); token.dispose(); }
  } });
}

module.exports = { configure, describe, remember };
