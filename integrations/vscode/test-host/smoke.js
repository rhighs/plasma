'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const vscode = require('vscode');

exports.run = async function () {
  const { workspace, window, extensions, commands } = vscode;
  const [folder] = workspace.workspaceFolders || [];
  const run = path.dirname(folder?.uri.fsPath || '');
  assert.equal(run, process.env.PLASMA_TEST_RUN);
  assert.match(path.basename(run), /^plasma-host\.[A-Za-z0-9]+$/);
  assert.equal(folder.uri.fsPath, path.join(run, 'workspace'));
  const sourcePath = path.join(folder.uri.fsPath, 'source.txt');
  const check = [];
  let edited;
  try {
    assert.equal(workspace.workspaceFolders.length, 1);
    assert.equal(vscode.version, (await fs.readFile(path.join(run, 'version'), 'utf8')).split('\n')[0]);
    const config = workspace.getConfiguration('plasmaPair', folder.uri);
    assert.equal(config.get('executable'), path.join(run, 'plasma'));
    assert.equal(config.inspect('executable').defaultValue, 'plasma');
    assert.equal(config.get('inlineShortcut'), true);
    assert.deepEqual(config.get('models'), ['smoke-only']);
    assert.deepEqual(config.inspect('models').defaultValue, []);
    const extension = extensions.getExtension('local.plasma-pair');
    assert.ok(extension, 'extension under development was not found');
    assert.equal(await fs.realpath(extension.extensionPath), path.dirname(__dirname));
    await extension.activate();
    const registered = await commands.getCommands();
    const contributions = extension.packageJSON.contributes;
    for (const name of ['ask', 'openChat', 'settings', 'actions', 'showWhy', 'inline', 'dismissInline', 'reply', 'cancel']) {
      const id = 'plasma.' + name;
      assert.ok(contributions.commands.some(c => c.command === id) && registered.includes(id), id);
    }
    const binding = contributions.keybindings.find(k => k.command === 'plasma.inline');
    assert.equal(binding.mac, 'cmd+k');
    assert.match(binding.when, /editorTextFocus/);
    assert.match(binding.when, /isWorkspaceTrusted/);
    assert.match(binding.when, /config\.plasmaPair\.inlineShortcut/);
    const participant = contributions.chatParticipants.find(p => p.id === 'plasma.pair');
    assert.equal(participant.name, 'plasma');
    assert.deepEqual(participant.commands.map(c => c.name).sort(), ['actions', 'settings', 'why']);
    check.push('Nine command IDs, @plasma with three slash commands, Cmd+K binding and both effective settings verified.');

    const { createTools } = require(path.join(extension.extensionPath, 'editor'));
    const doc = await workspace.openTextDocument(vscode.Uri.file(sourcePath));
    const source = await window.showTextDocument(doc, vscode.ViewColumn.One);
    const text = 'unsaved value';
    assert.ok(await source.edit(e => e.replace(doc.lineAt(0).range, text)));
    edited = doc;
    assert.ok(doc.isDirty);
    const selection = new vscode.Selection(0, 0, 0, text.length);
    source.selection = selection;
    const tool = createTools(vscode, folder, source, { allowEdit: false });
    const context = await tool('context', {});
    assert.equal(context.text, text);
    assert.equal(context.path, 'source.txt');
    assert.equal(context.version, doc.version);
    assert.equal(await fs.readFile(sourcePath, 'utf8'), 'disk value\n');
    await assert.rejects(tool('context', { path: '../data/User/settings.json' }));
    check.push('Scoped context returned the dirty selection and current version, not disk text; rejected a path outside the workspace.');

    const testPath = 'example.test.txt';
    const focusChanges = [];
    const listener = window.onDidChangeActiveTextEditor(editor => focusChanges.push(editor?.document.uri.fsPath));
    try {
      await tool('reveal', { path: testPath, start_line: 2, end_line: 3 });
      const test = window.visibleTextEditors.find(e => e.document.uri.fsPath === path.join(folder.uri.fsPath, testPath));
      assert.ok(test, 'test document not visible');
      assert.equal(test.viewColumn, vscode.ViewColumn.Two);
      assert.equal(test.document.getText(test.selection), 'expected value\ncomparison');
      assert.equal(source.viewColumn, vscode.ViewColumn.One);
      assert.equal(window.activeTextEditor, source);
      assert.ok(source.selection.isEqual(selection));
      assert.ok(focusChanges.every(file => file === sourcePath), 'focus left source during reveal');
      check.push('Revealed test lines 2–3 in column two; source kept focus and its selection in column one.');
    } finally { listener.dispose(); }

    const visibleReply = () => window.visibleTextEditors.find(e => e.document.uri.scheme === 'plasma-reply');
    const replyText = 'Deterministic smoke reply.';
    await commands.executeCommand('plasma.showWhy');
    const trace = (await fs.readFile(path.join(run, 'events'), 'utf8')).trim().split('\n');
    assert.deepEqual(trace, ['initialize', 'session/new', 'session/prompt', 'session/close', 'session/delete']);
    await commands.executeCommand('plasma.reply');
    assert.equal(visibleReply()?.document.getText(), replyText, 'missing streamed reply');
    assert.equal(window.activeTextEditor, source);
    check.push('Show Me Why sent the dirty selection to the fake Plasma; Show Last Reply displayed both chunks beside the source. Session closed and deleted.');
    await commands.executeCommand('plasma.settings');
    const afterSettings = (await fs.readFile(path.join(run, 'events'), 'utf8')).trim().split('\n');
    assert.deepEqual(afterSettings.slice(trace.length), ['initialize', 'session/new', 'session/close', 'session/delete']);
    check.push('Settings queried the fixture and closed its session without sending a model prompt.');
  } catch (error) {
    await fs.writeFile(path.join(run, 'failure'), error.stack + '\n');
    throw error;
  } finally {
    if (edited?.isDirty) {
      await window.showTextDocument(edited, vscode.ViewColumn.One);
      await commands.executeCommand('workbench.action.files.revert');
      assert.ok(!edited.isDirty, 'fixture still dirty at shutdown');
    }
  }
  await fs.writeFile(path.join(run, 'pass'), [`PASS (VS Code ${vscode.version})`, ...check, ''].join('\n'));
};
