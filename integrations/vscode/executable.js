'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

function isFileExecutable(file, win) {
  try {
    fs.accessSync(file, win ? fs.constants.F_OK : fs.constants.X_OK);
    return fs.statSync(file).isFile();
  } catch {
    return false;
  }
}

function resolveExecutable(configured, {
  platform = process.platform,
  env = process.env,
  homedir = os.homedir(),
  exists,
} = {}) {
  const win = platform === 'win32';
  const defaultName = typeof configured === 'string' &&
    (configured === 'plasma' || (win && configured.toLowerCase() === 'plasma.exe'));
  if (!defaultName) return configured;
  const pathApi = win ? path.win32 : path.posix;
  const name = win ? 'plasma.exe' : 'plasma';
  const rawPath = win ? (env.PATH || env.Path || '') : (env.PATH || '');
  const pathDirs = rawPath
    .split(pathApi.delimiter)
    .map(dir => (win ? dir.replace(/^"|"$/g, '') : dir))
    .filter(dir => dir && pathApi.isAbsolute(dir));
  const fallbacks = [];
  if (win) {
    const localAppData = env.LOCALAPPDATA && pathApi.isAbsolute(env.LOCALAPPDATA)
      ? env.LOCALAPPDATA
      : pathApi.join(homedir, 'AppData', 'Local');
    fallbacks.push(pathApi.join(localAppData, 'plasma', 'bin'));
  }
  fallbacks.push(pathApi.join(homedir, '.local', 'bin'));
  const check = exists || (file => isFileExecutable(file, win));
  for (const dir of [...pathDirs, ...fallbacks]) {
    const file = pathApi.join(dir, name);
    if (check(file)) return file;
  }
  return configured;
}

function executable(vscode, folder, options) {
  const configured = vscode.workspace.getConfiguration('plasmaPair', folder.uri).get('executable', 'plasma');
  return resolveExecutable(configured, options);
}

module.exports = { executable, resolveExecutable };
