'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

function executable(vscode, folder) {
  const configured = vscode.workspace.getConfiguration('plasmaPair', folder.uri).get('executable', 'plasma');
  if (configured !== 'plasma') return configured;
  const dirs = [...(process.env.PATH || '').split(path.delimiter).filter(path.isAbsolute), path.join(os.homedir(), '.local', 'bin')];
  for (const dir of dirs) {
    const file = path.join(dir, 'plasma');
    try { fs.accessSync(file, fs.constants.X_OK); if (fs.statSync(file).isFile()) return file; } catch {}
  }
  return configured;
}
module.exports = { executable };
