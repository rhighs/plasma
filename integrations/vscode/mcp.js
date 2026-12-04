'use strict';

const net = require('node:net');

const LIMIT = 1024 * 1024;
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const path = { type: 'string', minLength: 1, maxLength: 4096 };
const line = { type: 'integer', minimum: 1 };
const range = { path, start_line: line, end_line: line };
const tools = [
  ['context', 'Read text and its document version. Without a path, use the source editor.', range, []],
  ['reveal', 'Show an inclusive range of lines in a workspace file.', range, Object.keys(range)],
  ['split', 'Split the source pane when explicitly requested.', { direction: { type: 'string', enum: ['horizontal', 'vertical'], maxLength: 10 } }, ['direction']],
  ['file_tree', 'Show Explorer when explicitly requested.', {}, []],
  ['find_files', 'Open the interactive file picker when explicitly requested.', {}, []],
  ['edit', 'Replace the contents of inclusive lines at the given document version.',
    { ...range, text: { type: 'string', maxLength: 262144 }, version: line }, [...Object.keys(range), 'text', 'version']],
].map(([name, description, properties, required]) => ({ name, description,
  inputSchema: { type: 'object', properties, required, additionalProperties: false } }));

function checkArgs(name, args) {
  const schema = tools.find(t => t.name === name)?.inputSchema;
  if (!schema || !object(args) || schema.required.some(k => !Object.hasOwn(args, k))) return false;
  for (const [k, v] of Object.entries(args)) {
    if (!Object.hasOwn(schema.properties, k)) return false;
    const s = schema.properties[k];
    if (s.enum && !s.enum.includes(v)) return false;
    if (s.type === 'integer' ? !(Number.isSafeInteger(v) && v >= s.minimum) :
      !(typeof v === 'string' && v.length >= (s.minLength || 0) && v.length <= s.maxLength)) return false;
  }
  return !(args.end_line < args.start_line);
}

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

function serve(socket, call) {
  let ready = false;
  async function handle({ id, method, params }) {
    if (id == null) return;
    const reply = result => send(socket, { id, result });
    const error = (code, message) => send(socket, { id, error: { code, message } });
    if (method === 'initialize') {
      ready = true;
      const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
      return reply({ protocolVersion: versions.includes(params?.protocolVersion) ? params.protocolVersion : versions[0],
        capabilities: { tools: {} }, serverInfo: { name: 'vscode', version: '1' } });
    }
    if (method === 'ping') return reply({});
    if (!ready) return error(-32600, 'Initialize first');
    if (method === 'tools/list') return reply({ tools });
    if (method !== 'tools/call') return error(-32601, 'Method not found');
    const name = params?.name, args = params?.arguments === undefined ? {} : params.arguments;
    if (!checkArgs(name, args)) return error(-32602, 'Unknown tool or invalid arguments');
    let result;
    try {
      const value = await call(name, args);
      if (!object(value)) throw Error('Editor tool must return an object');
      const text = JSON.stringify(value);
      if (Buffer.byteLength(text) > LIMIT / 2) throw Error('Editor result too large');
      result = { content: [{ type: 'text', text }] };
    } catch (e) { result = { isError: true, content: [{ type: 'text', text: String(e?.message || e).slice(0, 2048) }] }; }
    if (!socket.destroyed) reply(result);
  }
  messages(socket, msg => handle(msg).catch(() => socket.destroy()), () => socket.destroy());
}

if (require.main === module) {
  const socket = net.createConnection(process.argv[2]);
  const exit = code => { socket.destroy(); process.exit(code); };
  socket.on('error', () => exit(1));
  process.stdin.on('error', () => exit(1));
  process.stdout.on('error', () => exit(1));
  socket.on('close', () => { process.stdin.destroy(); });
  process.stdin.pipe(socket).pipe(process.stdout);
}

module.exports = { messages, send, serve };
