'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { createInterface } = require('node:readline');
const { run } = require('../transport');

const write = (stream, msg) => stream.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n');

async function fixture(mode, realPlasma) {
  const root = process.cwd(), sid = 'only-this-session';
  const log = line => fs.appendFileSync('events', line + '\n');
  const update = (update, sessionId = sid) => write(process.stdout, { method: 'session/update', params: { sessionId, update } });
  const lines = input => createInterface({ input })[Symbol.asyncIterator]();
  let plasma, fromPlasma;
  if (mode === 'real') {
    const env = { HOME: root, PATH: '/usr/bin:/bin', TMPDIR: root, XDG_RUNTIME_DIR: root };
    for (const k of ['CONFIG', 'DATA', 'STATE', 'CACHE']) env[`XDG_${k}_HOME`] = path.join(root, k);
    plasma = spawn(realPlasma, ['acp', '--dir', root], { env, stdio: ['pipe', 'pipe', 'inherit'] });
    fromPlasma = lines(plasma.stdout);
  }
  try {
    for await (const line of lines(process.stdin)) {
      const msg = JSON.parse(line), { id, params, method } = msg;
      if (id === 'approval' && !method) {
        assert.equal(msg.error.code, -32601);
        assert.match(msg.error.message, /not support.*permission/i);
        assert.equal(msg.result, undefined);
        log('permission unsupported');
        update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'end_turn' });
        continue;
      }
      log(method);
      if (plasma) {
        if (method === 'session/prompt') { write(process.stdout, { id, error: { code: -1, message: 'Handshake complete; prompt not forwarded' } }); continue; }
        if (method === 'session/cancel') continue;
        assert.ok(['initialize', 'session/new', 'session/close', 'session/delete'].includes(method));
        write(plasma.stdin, msg);
        let response;
        do { response = JSON.parse((await fromPlasma.next()).value); } while (response.id !== id);
        if (response.result) log('accepted ' + method);
        write(process.stdout, response);
        continue;
      }
      let result = {};
      if (method === 'initialize') {
        if (mode === 'crash') process.exit(19);
        if (mode === 'oversize') { process.stdout.write('x'.repeat(1024 * 1024 + 1)); continue; }
        assert.equal(params.protocolVersion, 2);
        assert.deepEqual(params.capabilities, {});
        result.protocolVersion = mode === 'wrong-version' ? 1 : 2;
      }
      if (method === 'session/new') {
        assert.equal(params.cwd, root);
        assert.deepEqual(params.mcpServers, []);
        if (mode === 'settings') {
          const saved = fs.existsSync('selected') ? JSON.parse(fs.readFileSync('selected')) : {};
          const options = values => values.map(value => ({ value, name: value.toUpperCase() }));
          const configOptions = fs.existsSync('legacy') ? undefined : [
            { configId: 'model', type: 'select', currentValue: saved.model || 'e', options: [{ group: 'provider', options: options(['a', 'b', 'c', 'd', 'e', 'f']) }] },
            { configId: 'thought_level', type: 'select', currentValue: saved.thought_level || 'low', options: options(['low', 'high']) },
            { configId: 'other', type: 'select', options: options(['unsafe']) }
          ];
          write(process.stdout, { id, result: { sessionId: sid, configOptions } });
          continue;
        }
        result.sessionId = sid;
        if (mode === 'rich') {
          result.configOptions = [
            { configId: 'model', type: 'select', currentValue: 'openai/gpt-5', options: [{ value: 'openai/gpt-5', name: 'gpt-5' }] },
            { configId: 'thought_level', type: 'select', currentValue: 'medium', options: [{ value: 'medium', name: 'medium' }] },
          ];
        }
      }
      if (method === 'session/set_config_option') {
        assert.equal(mode, 'settings');
        assert.equal(params.type, 'id');
        const { sessionId, configId, value } = params;
        assert.equal(sessionId, sid);
        assert.ok(({ model: ['a', 'b', 'c', 'd', 'e', 'f'], thought_level: ['low', 'high'] })[configId]?.includes(value));
        const selected = fs.existsSync('selected') ? JSON.parse(fs.readFileSync('selected')) : {};
        fs.writeFileSync('selected', JSON.stringify({ ...selected, [configId]: value }));
      }
      if (method === 'session/prompt') {
        assert.equal(params.sessionId, sid);
        assert.deepEqual(params.prompt, [{ type: 'text', text: 'local test' }]);
        assert.ok(params.idempotencyKey);
        write(process.stdout, { id, result: {} });
        const text = text => ({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } });
        update(text('wrong session'), 'other');
        if (mode === 'rich') {
          update({ sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'Checking ' } });
          update({ sessionUpdate: 'agent_thought', content: [{ type: 'text', text: 'types' }] });
          update({
            sessionUpdate: 'tool_call_update',
            toolCallId: 'tc1',
            name: 'read',
            title: 'Read src/a.rs',
            kind: 'read',
            status: 'in_progress',
            locations: [{ path: path.join(root, 'src/a.rs'), line: 12 }],
          });
          update({
            sessionUpdate: 'tool_call_update',
            toolCallId: 'tc1',
            status: 'completed',
            content: [{ type: 'diff', patch: { format: 'git_patch', text: 'diff --git a b' } }],
          });
          update({
            sessionUpdate: 'plan_update',
            plan: { type: 'items', planId: 'default', entries: [{ content: 'Read file', status: 'completed' }, { content: 'Fix bug', status: 'in_progress' }] },
          });
          update({
            sessionUpdate: 'plan_update',
            content: { items: [{ content: 'Verify', status: 'pending' }] },
          });
          update({
            sessionUpdate: 'plan_update',
            entries: [{ content: 'Flat', status: 'completed' }],
          });
          update({ sessionUpdate: 'plan_removed', planId: 'default' });
          update({ sessionUpdate: 'usage_update', used: 1200, size: 128000, cost: { amount: 0.0123, currency: 'USD' } });
          update({ sessionUpdate: 'compaction_update', compactionId: 'c1', status: 'in_progress' });
          update({ sessionUpdate: 'compaction_update', compactionId: 'c1', status: 'completed' });
          update({ sessionUpdate: 'notice', severity: 'warning', title: 'Retrying', description: 'transient' });
          update({
            sessionUpdate: 'config_option_update',
            configOptions: [
              { configId: 'model', type: 'select', currentValue: 'anthropic/claude-sonnet', options: [{ value: 'anthropic/claude-sonnet', name: 'claude-sonnet' }] },
            ],
          });
          update(text('Done'));
          update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'end_turn' });
          continue;
        }
        if (mode === 'agent-message') {
          update({
            sessionUpdate: 'agent_message',
            messageId: 'm1',
            content: [{ type: 'text', text: 'Part 1 ' }, { type: 'image', data: 'ignored' }, { type: 'text', text: 'Part 2' }],
          });
          update({ sessionUpdate: 'agent_message', messageId: 'm1', content: [] });
          update({ sessionUpdate: 'agent_message', messageId: 'm2', content: { type: 'text', text: ' Final' } });
          update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'end_turn' });
          continue;
        }
        if (mode === 'idle-error-data') {
          update({
            sessionUpdate: 'state_update',
            state: 'idle',
            stopReason: 'error',
            error: { code: -32603, message: 'Internal error', data: 'Rate limit exceeded' },
          });
          continue;
        }
        if (mode === 'idle-error-message') {
          update({
            sessionUpdate: 'state_update',
            state: 'idle',
            stopReason: 'error',
            error: { code: -32603, message: 'Provider unavailable' },
          });
          continue;
        }
        if (mode === 'idle-error-empty') {
          update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'error' });
          continue;
        }
        if (mode.startsWith('stop-')) {
          update({ sessionUpdate: 'state_update', state: 'idle', stopReason: mode.slice(5) });
          continue;
        }
        if (mode === 'oversize-thought') {
          const big = 't'.repeat(512 * 1024);
          for (let i = 0; i < 9; i++) update({ sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: big } });
          continue;
        }
        update(text('start'));
        if (mode === 'cancel') continue;
        if (mode === 'stall-cleanup') {
          update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'end_turn' });
          process.on('SIGTERM', () => {});
          setInterval(() => {}, 60_000);
          continue;
        }
        if (mode === 'permission') {
          write(process.stdout, { method: 'session/request_permission', id: 'approval', params: { sessionId: sid } });
          continue;
        }
        update(text('done'));
        update({ sessionUpdate: 'state_update', state: 'idle', stopReason: 'end_turn' });
        continue;
      }
      if (mode === 'stall-cleanup' && ['session/close', 'session/delete'].includes(method)) continue;
      if (id != null) write(process.stdout, { id, result });
    }
  } finally { plasma?.stdin.end(); }
}

function setup(t, mode, realPlasma) {
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'plasma-transport-test-')));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const plasmaPath = path.join(root, 'plasma');
  fs.writeFileSync(plasmaPath, `#!${process.execPath}\nprocess.argv.splice(2,Infinity,'--fixture',${JSON.stringify(mode)},${JSON.stringify(realPlasma)}); require(${JSON.stringify(__filename)});`, { mode: 0o700 });
  return { root, prompt: 'local test', plasmaPath, onText() {} };
}
module.exports = { setup };

if (process.argv[2] === '--fixture') {
  fixture(...process.argv.slice(3)).catch(e => { console.error(e); process.exit(1); });
} else if (require.main === module) {
  const test = require('node:test');
  const events = root => fs.readFileSync(path.join(root, 'events'), 'utf8');
  test('core chat streams only this session and closes without deleting unanswered questions', async t => {
    const opts = setup(t, 'normal'), chunks = [];
    await run({ ...opts, onText: c => chunks.push(c) });
    assert.deepEqual(chunks, ['start', 'done']);
    assert.equal(events(opts.root), 'initialize\nsession/new\nsession/prompt\nsession/close\n');
  });
  test('a permission request is unsupported, not an approval or a user cancellation', async t => {
    const opts = setup(t, 'permission'), notices = [];
    await run({ ...opts, onNotice: n => notices.push(n) });
    assert.match(events(opts.root), /permission unsupported/);
    assert.match(notices[0].title, /No permission was granted/);
  });
  test('time spent reading a settings picker does not expire the session', async t => {
    const opts = setup(t, 'settings');
    t.mock.timers.enable({ apis: ['setTimeout'] });
    await run({ ...opts, configure() {
      t.mock.timers.tick(10 * 60_000);
      t.mock.timers.reset();
      return { configId: 'model', value: 'a' };
    } });
    assert.match(events(opts.root), /session\/set_config_option/);
  });
  test('configure rejects unseen choices and cleans up without a prompt or write', async t => {
    const opts = setup(t, 'settings');
    await assert.rejects(run({ ...opts, configure: () => ({ configId: 'model', value: 'absent' }) }), /not offered/);
    assert.equal(events(opts.root), 'initialize\nsession/new\nsession/close\nsession/delete\n');
  });
  test('stopping an open picker cancels configuration without a write', async t => {
    const opts = setup(t, 'settings'), ctl = new AbortController();
    let picker;
    await assert.rejects(run({ ...opts, signal: ctl.signal, configure: (_, signal) => {
      picker = signal; ctl.abort(); return new Promise(() => {});
    } }), { name: 'AbortError' });
    assert.ok(picker.aborted);
    assert.equal(events(opts.root), 'initialize\nsession/new\nsession/close\nsession/delete\n');
  });
  test('an admitted chat turn can wait past five minutes until the user stops it', { timeout: 8000 }, async t => {
    const opts = setup(t, 'cancel'), ctl = new AbortController();
    t.mock.timers.enable({ apis: ['setTimeout'] });
    await assert.rejects(run({ ...opts, signal: ctl.signal, onText() {
      setImmediate(() => {
        t.mock.timers.tick(10 * 60_000);
        t.mock.timers.reset();
        ctl.abort();
      });
    } }), { name: 'AbortError' });
    assert.match(events(opts.root), /session\/cancel\nsession\/close\n$/);
  });
  test('bounds shutdown even if Plasma ignores close, EOF and SIGTERM', { timeout: 8000 }, async t => {
    const opts = await setup(t, 'stall-cleanup');
    await assert.rejects(run(opts), /session\/close timed out/);
  });
  for (const [mode, error] of [['crash', /closed|exited/], ['wrong-version', /ACP v2/], ['oversize', /too large/]]) {
    test(`rejects ${mode}`, { timeout: 8000 }, async t => assert.rejects(run(await setup(t, mode)), error));
  }
  test('streams thoughts, tool updates, plans, usage, compaction, notices and config options without extra RPCs', { timeout: 12_000 }, async t => {
    const opts = await setup(t, 'rich');
    const chunks = [], thoughts = [], tools = [], plans = [], usages = [], compactions = [], notices = [], configs = [];
    await run({
      ...opts,
      onText: c => chunks.push(c),
      onThought: c => thoughts.push(c),
      onToolUpdate: u => tools.push(u),
      onPlan: p => plans.push(p),
      onUsage: u => usages.push(u),
      onCompaction: c => compactions.push(c),
      onNotice: n => notices.push(n),
      onConfig: c => configs.push(c),
    });
    assert.deepEqual(chunks, ['Done']);
    assert.deepEqual(thoughts, ['Checking ', 'types']);
    assert.equal(tools.length, 2);
    assert.equal(tools[0].title, 'Read src/a.rs');
    assert.deepEqual(tools[0].locations, [{ path: path.join(opts.root, 'src/a.rs'), line: 12 }]);
    assert.equal(tools[0].hasDiff, false);
    assert.equal(tools[1].status, 'completed');
    assert.equal(tools[1].hasDiff, true);
    assert.deepEqual(plans, [
      [{ content: 'Read file', status: 'completed', priority: undefined }, { content: 'Fix bug', status: 'in_progress', priority: undefined }],
      [{ content: 'Verify', status: 'pending', priority: undefined }],
      [{ content: 'Flat', status: 'completed', priority: undefined }],
      [],
    ]);
    assert.deepEqual(usages, [{ used: 1200, size: 128000, cost: { amount: 0.0123, currency: 'USD' } }]);
    assert.deepEqual(compactions, ['in_progress', 'completed']);
    assert.deepEqual(notices, [{ title: 'Retrying', description: 'transient', severity: 'warning' }]);
    assert.deepEqual(configs.map(list => list.map(o => [o.configId, o.currentValue])), [
      [['model', 'openai/gpt-5'], ['thought_level', 'medium']],
      [['model', 'anthropic/claude-sonnet']],
    ]);
    assert.equal(events(opts.root), 'initialize\nsession/new\nsession/prompt\nsession/close\n');
  });
  test('handles agent_message text blocks and empty retry resets', { timeout: 8000 }, async t => {
    const opts = setup(t, 'agent-message'), chunks = [];
    await run({ ...opts, onText: c => chunks.push(c) });
    assert.deepEqual(chunks, ['Part 1 Part 2', ' Final']);
  });
  test('surfaces error data or message on idle error stopReason', { timeout: 8000 }, async t => {
    await assert.rejects(run(setup(t, 'idle-error-data')), err => {
      assert.equal(err.message, 'Rate limit exceeded');
      return true;
    });
    await assert.rejects(run(setup(t, 'idle-error-message')), err => {
      assert.equal(err.message, 'Provider unavailable');
      return true;
    });
    await assert.rejects(run(setup(t, 'idle-error-empty')), err => {
      assert.equal(err.message, 'Plasma stopped: error');
      return true;
    });
  });
  test('max_tokens and refusal stops resolve with a warning notice', { timeout: 8000 }, async t => {
    for (const reason of ['max_tokens', 'refusal']) {
      const notices = [];
      await run({ ...setup(t, `stop-${reason}`), onNotice: n => notices.push(n) });
      assert.deepEqual(notices, [{ title: `Plasma stopped: ${reason}`, severity: 'warning' }]);
    }
    await assert.rejects(run(setup(t, 'stop-pause_turn')), /Plasma stopped: pause_turn/);
  });
  test('caps oversized thought streams and cleans up', { timeout: 8000 }, async t => {
    const opts = await setup(t, 'oversize-thought');
    await assert.rejects(run({ ...opts, onThought() {} }), /thought too large/i);
  });
  const installed = (process.env.PATH || '').split(path.delimiter).map(d => path.resolve(d, 'plasma')).find(p => {
    try { fs.accessSync(p, fs.constants.X_OK); return fs.statSync(p).isFile(); } catch { return false; }
  });
  test('installed Plasma accepts core chat session in isolated HOME/XDG; never forwards prompt',
    { skip: installed ? false : 'plasma not installed', timeout: 20_000 }, async t => {
      const opts = await setup(t, 'real', installed);
      await assert.rejects(run(opts), /Handshake complete; prompt not forwarded/);
      for (const method of ['initialize', 'session/new', 'session/close']) assert.ok(events(opts.root).includes('accepted ' + method));
    });
}
