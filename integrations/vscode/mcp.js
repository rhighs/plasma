'use strict';

const LIMIT = 1024 * 1024;
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);

function messages(input, handle, fail) {
  let parts = [], size = 0, broken = false;
  input.on('data', chunk => {
    if (broken) return;
    try {
      let start = 0;
      while (start < chunk.length) {
        const nl = chunk.indexOf(10, start);
        const piece = chunk.subarray(start, nl < 0 ? chunk.length : nl);
        size += piece.length;
        if (size > LIMIT) throw Error('Protocol message too large');
        if (piece.length) parts.push(piece);
        if (nl < 0) break;
        if (size) {
          const msg = JSON.parse(Buffer.concat(parts, size).toString('utf8'));
          if (!object(msg) || msg.jsonrpc !== '2.0') throw Error('Invalid JSON-RPC message');
          handle(msg);
        }
        parts = []; size = 0; start = nl + 1;
      }
    } catch (e) { broken = true; fail(e); }
  });
  input.on('error', fail);
}

function send(output, msg) {
  const data = JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n';
  if (!output.writable || output.destroyed) throw Error('Protocol connection closed');
  if (output.writableLength + Buffer.byteLength(data) > LIMIT) throw Error('Protocol output too large');
  output.write(data);
}

module.exports = { messages, send };
