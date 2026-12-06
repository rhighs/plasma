'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { executable, resolveExecutable } = require('../executable');

test('Windows resolution finds plasma.exe on PATH and falls back to LOCALAPPDATA', () => {
  const onPath = new Set(['C:\\Tools\\bin\\plasma.exe']);
  assert.equal(
    resolveExecutable('plasma', {
      platform: 'win32',
      env: { Path: '"C:\\Tools\\bin";C:\\Windows\\System32', LOCALAPPDATA: 'C:\\Users\\dev\\AppData\\Local' },
      homedir: 'C:\\Users\\dev',
      exists: file => onPath.has(file),
    }),
    'C:\\Tools\\bin\\plasma.exe',
  );

  const inLocalAppData = new Set(['C:\\Users\\dev\\AppData\\Local\\plasma\\bin\\plasma.exe']);
  assert.equal(
    resolveExecutable('plasma', {
      platform: 'win32',
      env: { PATH: 'C:\\Windows\\System32', LOCALAPPDATA: 'C:\\Users\\dev\\AppData\\Local' },
      homedir: 'C:\\Users\\dev',
      exists: file => inLocalAppData.has(file),
    }),
    'C:\\Users\\dev\\AppData\\Local\\plasma\\bin\\plasma.exe',
  );

  assert.equal(
    resolveExecutable('plasma.exe', {
      platform: 'win32',
      env: { PATH: '' },
      homedir: 'C:\\Users\\dev',
      exists: file => inLocalAppData.has(file),
    }),
    'C:\\Users\\dev\\AppData\\Local\\plasma\\bin\\plasma.exe',
  );

  assert.equal(
    resolveExecutable('D:\\custom\\plasma.exe', {
      platform: 'win32',
      env: { PATH: 'C:\\Tools\\bin' },
      homedir: 'C:\\Users\\dev',
      exists: () => true,
    }),
    'D:\\custom\\plasma.exe',
  );

  assert.equal(
    resolveExecutable('plasma', {
      platform: 'win32',
      env: { PATH: 'C:\\Windows\\System32', LOCALAPPDATA: 'C:\\Users\\dev\\AppData\\Local' },
      homedir: 'C:\\Users\\dev',
      exists: () => false,
    }),
    'plasma',
  );
});

test('Unix resolution checks PATH then ~/.local/bin and requires an executable file', async t => {
  const root = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), 'plasma-exec-')));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  const pathDir = path.join(root, 'path-bin');
  const homeDir = path.join(root, 'home');
  const localBin = path.join(homeDir, '.local', 'bin');
  await fs.mkdir(pathDir, { recursive: true });
  await fs.mkdir(localBin, { recursive: true });

  const localExe = path.join(localBin, 'plasma');
  await fs.writeFile(localExe, '#!/bin/sh\n', { mode: 0o700 });
  const nonExec = path.join(pathDir, 'plasma');
  await fs.writeFile(nonExec, '#!/bin/sh\n', { mode: 0o600 });

  assert.equal(
    resolveExecutable('plasma', { platform: 'darwin', env: { PATH: pathDir }, homedir: homeDir }),
    localExe,
  );

  await fs.chmod(nonExec, 0o700);
  assert.equal(
    resolveExecutable('plasma', { platform: 'darwin', env: { PATH: pathDir }, homedir: homeDir }),
    nonExec,
  );

  const vscode = {
    workspace: {
      getConfiguration: () => ({ get: (_, fallback) => fallback }),
    },
  };
  assert.equal(
    executable(vscode, { uri: { scheme: 'file', fsPath: root } }, { platform: 'darwin', env: { PATH: pathDir }, homedir: homeDir }),
    nonExec,
  );
});
