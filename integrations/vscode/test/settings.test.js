'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { configure, describe, remember } = require('../settings');
const { setup } = require('./transport.test');

function settings(t, models = []) {
  const { root, plasmaPath } = setup(t, 'settings');
  const folder = { uri: { scheme: 'file', fsPath: root } };
  const editor = { document: { uri: { scheme: 'file', fsPath: path.join(root, 'a.js') } } };
  const picks = [], messages = [], answers = [];
  const vscode = {
    CancellationTokenSource: class { token = {}; dispose() {} cancel() {} },
    workspace: { isTrusted: true, workspaceFolders: [folder],
      getWorkspaceFolder(uri) { assert.equal(uri, editor.document.uri); return folder; },
      getConfiguration(section, scope) {
        assert.equal(section, 'plasmaPair'); assert.equal(scope, folder.uri);
        return { get: key => ({ executable: plasmaPath, models })[key] };
      } },
    window: {
      showQuickPick(items) { picks.push(items); return items[answers.shift()]; },
      showInformationMessage(text) { messages.push(text); },
    },
  };
  const pick = (...indices) => { answers.push(...indices); return configure(vscode, editor); };
  return { root, folder, editor, vscode, picks, messages, pick, events: () => fs.readFileSync(path.join(root, 'events'), 'utf8') };
}

test('native picker intersects allowed models in order, caps at four and remembers model and effort in fresh sessions', async t => {
  const f = settings(t, ['missing', 'c', 'c', 'd', 'a', 'f', 'b']);
  await f.pick(0, 0);
  assert.deepEqual(f.picks[1].map(x => x.value), ['c', 'd', 'a', 'f']);
  await f.pick(1, 1);
  assert.deepEqual(f.picks[3].map(x => x.value), ['low', 'high']);
  await f.pick();
  assert.deepEqual(f.picks.at(-1).map(x => [x.label, x.description]), [['Model', 'c'], ['Reasoning effort', 'high']]);
  assert.equal(f.events().split('session/set_config_option').length - 1, 2);
  assert.ok(!f.events().includes('session/prompt'));
});

test('automatic list starts with current model; cancelling or choosing current never writes', async t => {
  const f = settings(t);
  await f.pick(0); await f.pick(0, 0);
  assert.deepEqual(f.picks[1].map(x => x.value), ['e', 'a', 'b', 'c']);
  assert.ok(!f.events().includes('session/set_config_option'));
});

test('unavailable allowlist and old servers explain why there are no choices; neither guesses a model', async t => {
  const f = settings(t, ['missing']);
  await f.pick(0);
  assert.match(f.messages[0], /plasmaPair.models/);
  fs.writeFileSync(path.join(f.root, 'legacy'), '');
  await f.pick();
  assert.match(f.messages[1], /did not offer/);
  assert.equal(f.picks.length, 1);
  assert.ok(!f.events().includes('session/set_config_option'));
});

test('no-editor settings ask for a root in a multi-root workspace; untrusted or outside files cannot configure', async t => {
  const f = settings(t);
  f.vscode.workspace.workspaceFolders.unshift({ uri: { scheme: 'file', fsPath: '/unused' } });
  f.vscode.window.showWorkspaceFolderPick = () => f.folder;
  await configure(f.vscode);
  assert.equal(f.picks.length, 1);
  f.vscode.workspace.getWorkspaceFolder = () => undefined;
  await assert.rejects(f.pick(), /local workspace/);
  f.vscode.workspace.isTrusted = false;
  await assert.rejects(configure(f.vscode), /Trust/);
  assert.equal(f.events().split('session/new').length - 1, 1);
});

test('remember updates active model and effort and clears stale effort for non-reasoning models', () => {
  remember([
    { configId: 'model', currentValue: 'openai/gpt-5' },
    { configId: 'thought_level', currentValue: 'high' },
  ]);
  assert.deepEqual(describe(), { model: 'openai/gpt-5', effort: 'high' });
  remember([{ configId: 'model', currentValue: 'openai/gpt-4o-mini' }]);
  assert.deepEqual(describe(), { model: 'openai/gpt-4o-mini', effort: '' });
});
