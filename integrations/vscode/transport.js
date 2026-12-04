'use strict';

const fs = require('node:fs/promises');
const net = require('node:net');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { randomUUID } = require('node:crypto');
const { messages, send, serve } = require('./mcp');

function deferred() {
  let resolve, reject;
  const promise = new Promise((ok, no) => { resolve = ok; reject = no; });
  promise.catch(() => {});
  return { promise, resolve, reject };
}

function configSelects(options) {
  return (Array.isArray(options) ? options : []).filter(opt =>
    ['model', 'thought_level'].includes(opt?.configId) && opt.type === 'select' && Array.isArray(opt.options)
  ).map(opt => ({ ...opt, options: opt.options.flatMap(item => Array.isArray(item?.options) ? item.options : [item])
    .filter(item => typeof item?.value === 'string' && item.value) }));
}

function extractPlanEntries(u) {
  const raw = Array.isArray(u.plan?.entries) ? u.plan.entries
    : Array.isArray(u.content?.items) ? u.content.items
      : Array.isArray(u.entries) ? u.entries : null;
  if (!raw) return null;
  return raw.filter(item => item && typeof item.content === 'string').slice(0, 50).map(item => ({
    content: item.content.slice(0, 500),
    status: typeof item.status === 'string' ? item.status : 'pending',
    priority: typeof item.priority === 'string' ? item.priority : undefined,
  }));
}

function extractToolUpdate(u) {
  if (typeof u.toolCallId !== 'string' || !u.toolCallId) return null;
  const locations = Array.isArray(u.locations)
    ? u.locations.filter(loc => typeof loc?.path === 'string' && loc.path).slice(0, 8)
        .map(loc => ({ path: loc.path, line: Number.isSafeInteger(loc.line) && loc.line > 0 ? loc.line : undefined }))
    : undefined;
  const content = Array.isArray(u.content) ? u.content : undefined;
  const hasDiff = Array.isArray(content) && content.some(item =>
    item?.type === 'diff' || item?.patch?.format === 'git_patch' || typeof item?.git_patch === 'string'
  );
  return {
    toolCallId: u.toolCallId,
    title: typeof u.title === 'string' ? u.title : undefined,
    name: typeof u.name === 'string' ? u.name : undefined,
    kind: typeof u.kind === 'string' ? u.kind : undefined,
    status: typeof u.status === 'string' ? u.status : undefined,
    locations,
    content,
    hasDiff,
  };
}

async function run({
  root, prompt, configure, plasmaPath = 'plasma',
  onTool, onText, onConfig, onThought, onToolUpdate, onPlan, onUsage, onCompaction, onNotice, signal,
}) {
  if (!path.isAbsolute(root) || (configure !== undefined ? typeof configure !== 'function' :
      typeof prompt !== 'string' || !prompt.trim() || Buffer.byteLength(prompt) > 262144 ||
      typeof onTool !== 'function' || typeof onText !== 'function')) throw Error('Invalid Plasma run arguments');
  const abortError = () => Object.assign(Error('Plasma run cancelled'), { name: 'AbortError' });
  if (signal?.aborted) throw abortError();
  const dir = configure ? undefined : await fs.mkdtemp('/tmp/plasma-vscode-');
  const address = dir && path.join(dir, 'mcp.sock');
  const pending = new Map(), sockets = new Set();
  const idle = deferred(), stopped = deferred(), exited = deferred();
  let child, sessionId, failure, closing = false, prompted = false, busy = false;
  let nextId = 0, textBytes = 0, thoughtBytes = 0, stderr = '', toolTimer, turnDone = false;
  function fail(e) {
    if (!failure) failure = e;
    stopped.reject(e);
    for (const p of pending.values()) p.reject(e);
  }
  const abort = () => fail(abortError());
  signal?.addEventListener('abort', abort, { once: true });
  const deadline = setTimeout(() => fail(Error('Plasma turn timed out')), 5 * 60_000);
  const server = net.createServer(socket => {
    if (failure || closing || sockets.size >= 4) return socket.destroy();
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
    serve(socket, async (name, args) => {
      if (busy || failure || closing || turnDone || !prompted) throw Error('Editor unavailable');
      busy = true;
      toolTimer = setTimeout(() => fail(Error('Editor tool timed out')), 30_000);
      try { return await onTool(name, args); }
      finally { clearTimeout(toolTimer); busy = false; }
    });
  });
  server.on('error', fail);

  async function rpc(method, params, timeout = 15_000) {
    const id = ++nextId, p = deferred();
    pending.set(id, p);
    const timer = setTimeout(() => p.reject(Error(`${method} timed out`)), timeout);
    try { send(child.stdin, { method, params, id }); return await p.promise; }
    finally { clearTimeout(timer); pending.delete(id); }
  }
  function emitThought(text) {
    if (typeof text !== 'string' || !text) return;
    thoughtBytes += Buffer.byteLength(text);
    if (thoughtBytes > 4 * 1024 * 1024) throw Error('Plasma thought too large');
    onThought?.(text);
  }
  function receive(msg) {
    if (!msg.method) {
      const p = pending.get(msg.id);
      if (msg.error) p?.reject(Error(`Plasma: ${String(msg.error.message).slice(0, 2048)}`));
      else p?.resolve(msg.result);
    } else if (msg.id != null) {
      const answer = msg.method === 'session/request_permission' ? { result: { outcome: { outcome: 'cancelled' } } } :
        { error: { code: -32601, message: 'Method not supported' } };
      send(child.stdin, { id: msg.id, ...answer });
    } else if (msg.method === 'session/update' && !closing && !failure && !turnDone && msg.params?.sessionId === sessionId) {
      const u = msg.params.update;
      if (u?.sessionUpdate === 'config_option_update') {
        const configs = configSelects(u.configOptions);
        if (configs.length) onConfig?.(configs);
        return;
      }
      if (!prompted) return;
      if (u?.sessionUpdate === 'agent_message_chunk' && u.content?.type === 'text' && typeof u.content.text === 'string') {
        textBytes += Buffer.byteLength(u.content.text);
        if (textBytes > 4 * 1024 * 1024) throw Error('Plasma reply too large');
        onText(u.content.text);
      } else if (u?.sessionUpdate === 'agent_thought_chunk' && u.content?.type === 'text' && typeof u.content.text === 'string') {
        emitThought(u.content.text);
      } else if (u?.sessionUpdate === 'agent_thought') {
        if (Array.isArray(u.content)) {
          const text = u.content.filter(b => b?.type === 'text' && typeof b.text === 'string').map(b => b.text).join('');
          emitThought(text);
        } else if (u.content?.type === 'text' && typeof u.content.text === 'string') {
          emitThought(u.content.text);
        }
      } else if (u?.sessionUpdate === 'tool_call_update') {
        const update = extractToolUpdate(u);
        if (update) onToolUpdate?.(update);
      } else if (u?.sessionUpdate === 'plan_update') {
        const entries = extractPlanEntries(u);
        if (entries) onPlan?.(entries);
      } else if (u?.sessionUpdate === 'plan_removed') {
        onPlan?.([]);
      } else if (u?.sessionUpdate === 'usage_update') {
        if (typeof u.used === 'number' && Number.isFinite(u.used) && u.used >= 0 &&
            typeof u.size === 'number' && Number.isFinite(u.size) && u.size > 0) {
          const cost = u.cost && typeof u.cost.amount === 'number' && Number.isFinite(u.cost.amount)
            ? { amount: u.cost.amount, currency: typeof u.cost.currency === 'string' ? u.cost.currency : 'USD' }
            : undefined;
          onUsage?.({ used: u.used, size: u.size, cost });
        }
      } else if (u?.sessionUpdate === 'compaction_update') {
        if (typeof u.status === 'string') onCompaction?.(u.status);
      } else if (u?.sessionUpdate === 'notice') {
        if (typeof u.title === 'string' && u.title) {
          onNotice?.({
            title: u.title.slice(0, 500),
            description: typeof u.description === 'string' ? u.description.slice(0, 1000) : undefined,
            severity: typeof u.severity === 'string' ? u.severity : 'info',
          });
        }
      } else if (u?.sessionUpdate === 'state_update' && u.state === 'idle') {
        turnDone = true;
        if (u.stopReason === 'cancelled') idle.reject(abortError());
        else if (u.stopReason && u.stopReason !== 'end_turn') idle.reject(Error(`Plasma stopped: ${u.stopReason}`));
        else idle.resolve();
      }
    }
  }
  function kill(sig) {
    if (!child?.pid) return;
    try { process.kill(-child.pid, sig); } catch (e) { if (e.code !== 'ESRCH') throw e; }
  }
  async function waitExit(ms) {
    let timer;
    try { return await Promise.race([exited.promise, new Promise(ok => { timer = setTimeout(() => ok(false), ms); })]); }
    finally { clearTimeout(timer); }
  }
  try {
    if (address) await new Promise((ok, no) => { server.once('error', no); server.listen(address, ok); });
    if (signal?.aborted) throw abortError();
    child = spawn(plasmaPath, ['acp', '--dir', root], { cwd: root, detached: true, stdio: 'pipe' });
    child.on('error', fail);
    child.once('close', (code, sig) => {
      exited.resolve(true);
      fail(Error(`Plasma exited (${sig || code})${stderr ? ': ' + stderr.trim() : ''}`));
    });
    child.stdin.on('error', fail);
    child.stderr.on('data', chunk => { stderr = (stderr + chunk.toString()).slice(-2048); });
    child.stderr.on('error', fail);
    messages(child.stdout, receive, fail);
    child.stdout.on('end', () => fail(Error('Plasma output closed' + (stderr ? ': ' + stderr.trim() : ''))));
    const init = await rpc('initialize', { protocolVersion: 2, info: { name: 'vscode', version: '1' }, capabilities: {} });
    if (init?.protocolVersion !== 2) throw Error('Plasma did not negotiate ACP v2');
    if (failure) throw failure;
    const session = await rpc('session/new', { cwd: root, mcpServers: configure ? [] : [{ type: 'stdio', name: 'vscode', command: process.execPath,
      args: [path.join(__dirname, 'mcp.js'), address], env: [{ name: 'ELECTRON_RUN_AS_NODE', value: '1' }] }] });
    if (typeof session?.sessionId !== 'string' || !session.sessionId) throw Error('Missing Plasma session ID');
    sessionId = session.sessionId;
    if (failure) throw failure;
    const initialConfigs = configSelects(session.configOptions);
    if (initialConfigs.length) onConfig?.(initialConfigs);
    if (configure) {
      const options = initialConfigs;
      const observed = new Map(options.map(opt => [opt.configId, new Set(opt.options.map(item => item.value))]));
      const pick = new AbortController();
      try {
        const choice = await Promise.race([stopped.promise, configure(options, pick.signal)]);
        if (failure) throw failure;
        if (choice == null) return;
        const { configId, value } = choice;
        if (!observed.get(configId)?.has(value)) throw Error('Option not offered by Plasma');
        await rpc('session/set_config_option', { sessionId, configId, type: 'id', value });
      } finally { pick.abort(); }
      return;
    }
    prompted = true;
    await rpc('session/prompt', { sessionId, prompt: [{ type: 'text', text: prompt }], idempotencyKey: randomUUID() });
    await Promise.race([stopped.promise, idle.promise]);
  } catch (e) {
    failure = e;
    throw e;
  } finally {
    closing = true;
    clearTimeout(deadline); clearTimeout(toolTimer);
    signal?.removeEventListener('abort', abort);
    for (const socket of sockets) socket.destroy();
    const closed = server.listening && new Promise(ok => server.close(ok));
    const checkDeletion = !failure && sessionId;
    let deleted = false;
    try {
      if (child) {
        if (sessionId && child.stdin.writable && !child.stdin.destroyed) {
          if (!turnDone && prompted) { try { send(child.stdin, { method: 'session/cancel', params: { sessionId } }); } catch {} }
          await rpc('session/close', { sessionId }, 750).catch(() => {});
          try { await rpc('session/delete', { sessionId }, 750); deleted = true; } catch {}
        }
        child.stdin.end();
        if (!await waitExit(300)) { kill('SIGTERM'); if (!await waitExit(300)) kill('SIGKILL'); }
        child.stdout.destroy(); child.stderr.destroy(); child.stdin.destroy();
      }
    } finally {
      await closed;
      if (dir) await fs.rmdir(dir);
    }
    if (checkDeletion && !deleted) throw Error('Could not confirm deletion of the Plasma session');
  }
}

module.exports = { run };
