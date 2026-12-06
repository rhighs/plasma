local config = vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(arg[0], ':p')))
vim.opt.runtimepath:prepend(config)
vim.cmd.runtime('plugin/plasma.lua')
local api, fn, uv = vim.api, vim.fn, vim.uv

local ui = require('plasma.ui')
local status = require('plasma.status')
local chat = require('plasma.chat')
local editor = require('plasma.editor')

local root = fn.tempname()
local outside_dir = fn.tempname()
fn.mkdir(root, 'p')
fn.mkdir(outside_dir, 'p')
root = uv.fs_realpath(root)
outside_dir = uv.fs_realpath(outside_dir)

local src_file = root .. '/src.lua'
local outside_file = outside_dir .. '/secret.lua'
fn.writefile({ 'local m = {}', 'function m.one()', '  return 1', 'end', 'return m' }, src_file)
fn.writefile({ 'return "outside"' }, outside_file)

local function run_tests()
  local hl_names = {
    'PlasmaAccent', 'PlasmaUser', 'PlasmaAssistant', 'PlasmaMuted',
    'PlasmaToolRunning', 'PlasmaToolDone', 'PlasmaToolError', 'PlasmaThought',
    'PlasmaPlanActive', 'PlasmaPlanDone', 'PlasmaBorder', 'PlasmaRule',
    'PlasmaReveal', 'PlasmaRevealSoft', 'PlasmaSourceBeacon', 'PlasmaCodeBar',
  }
  api.nvim_exec_autocmds('ColorScheme', {})
  for _, name in ipairs(hl_names) do
    local def = api.nvim_get_hl(0, { name = name })
    assert(next(def) ~= nil, 'missing highlight: ' .. name)
  end
  assert(ui.format_elapsed(50) == nil)
  assert(ui.format_elapsed(1250) == '1.2s' or ui.format_elapsed(1250) == '1.3s')
  assert(ui.format_elapsed(65000) == '1m05s')
  assert(ui.context_pct({ used = 24, size = 100 }) == 24)
  assert(ui.context_pct({ used = 10, size = 0 }) == nil)
  assert(ui.truncate('héllo   wörld', 8) == 'héllo w…')
  assert(editor.resolve(root, 'src.lua') == src_file)
  assert(editor.resolve(root, outside_file) == nil)
  assert(editor.resolve(root, '../secret.lua') == nil)
  assert(editor.resolve(root, '.') == nil)

  vim.cmd.edit(fn.fnameescape(src_file))
  local src_win = api.nvim_get_current_win()
  local src_buf = api.nvim_get_current_buf()
  api.nvim_win_set_cursor(src_win, { 3, 0 })
  editor.track()
  local src_tick = api.nvim_buf_get_changedtick(src_buf)

  assert(status.state(src_buf) == nil and status.text(src_buf) == '')

  local status_events = 0
  api.nvim_create_autocmd('User', {
    pattern = 'PlasmaStatusChanged',
    callback = function() status_events = status_events + 1 end,
  })

  local job, request
  fn.jobstart = function(_, opts) job = opts; return 99 end
  fn.chanclose, fn.jobstop = function() end, function() end
  api.nvim_chan_send = function(_, line) request = vim.json.decode(line) end
  local function receive(msg) job.on_stdout(99, { vim.json.encode(msg), '' }) end
  local function reply(result) receive({ id = request.id, result = result }) end
  local function update(kind, fields)
    fields.sessionUpdate = kind
    receive({ method = 'session/update', params = { sessionId = 's1', update = fields } })
  end

  local live_ns = api.nvim_get_namespaces()['plasma-live']
  local tool_ns = api.nvim_get_namespaces()['plasma-tools']
  local chrome_ns = api.nvim_get_namespaces()['plasma-chrome']
  local beacon_ns = api.nvim_get_namespaces()['plasma-source-beacon']

  chat.ask({ args = 'inspect src' })
  local chat_win = assert(vim.iter(api.nvim_list_wins()):find(function(w) return w ~= src_win end))
  local chat_buf = api.nvim_win_get_buf(chat_win)
  assert(status.state(src_buf).active and status.state(src_buf).activity == 'Connecting')
  assert(status.text(src_buf):find('Plasma · Connecting', 1, true))

  reply({ protocolVersion = 2 })
  reply({
    sessionId = 's1',
    configOptions = {
      { type = 'select', configId = 'model', currentValue = 'anthropic/claude-sonnet-4', options = { { value = 'anthropic/claude-sonnet-4' } } },
      { type = 'select', configId = 'thought_level', currentValue = 'high', options = { { value = 'high' } } },
    },
  })
  reply({})
  update('state_update', { state = 'running' })

  local st = status.state(src_buf)
  assert(st.active and st.activity == 'Thinking' and st.model == 'claude-sonnet-4' and st.effort == 'high')
  assert(status.text(src_buf):find('Plasma · Thinking', 1, true))

  local beacons = api.nvim_buf_get_extmarks(src_buf, beacon_ns, 0, -1, { details = true })
  assert(#beacons == 1 and beacons[1][2] == 2, 'source beacon missing on anchor line')
  assert(beacons[1][4].virt_text[1][1]:find('Plasma · Thinking', 1, true))
  assert(api.nvim_buf_get_changedtick(src_buf) == src_tick)

  local chat_tick = api.nvim_buf_get_changedtick(chat_buf)
  update('agent_thought_chunk', { messageId = 't1', content = { type = 'text', text = 'First line\nInspecting edge cases' } })
  assert(api.nvim_buf_get_changedtick(chat_buf) == chat_tick)
  local live_marks = api.nvim_buf_get_extmarks(chat_buf, live_ns, 0, -1, { details = true })
  assert(#live_marks == 1)
  local function live_text()
    local marks = api.nvim_buf_get_extmarks(chat_buf, live_ns, 0, -1, { details = true })
    if #marks == 0 then return '' end
    local out = {}
    for _, line in ipairs(marks[1][4].virt_lines or {}) do
      local row = {}
      for _, chunk in ipairs(line) do row[#row + 1] = chunk[1] end
      out[#out + 1] = table.concat(row)
    end
    return table.concat(out, '\n')
  end
  assert(live_text():find('Inspecting edge cases', 1, true), live_text())

  update('tool_call_update', { toolCallId = 'tc1', name = 'read', kind = 'read', title = 'Read src.lua', status = 'pending' })
  local tool_tick = api.nvim_buf_get_changedtick(chat_buf)
  local tmarks = api.nvim_buf_get_extmarks(chat_buf, tool_ns, 0, -1, { details = true })
  assert(#tmarks == 1 and tmarks[1][4].hl_group == 'PlasmaToolRunning')
  update('tool_call_update', { toolCallId = 'tc1', status = 'completed' })
  assert(api.nvim_buf_get_changedtick(chat_buf) == tool_tick)
  tmarks = api.nvim_buf_get_extmarks(chat_buf, tool_ns, 0, -1, { details = true })
  assert(tmarks[1][4].hl_group == 'PlasmaToolDone' and tmarks[1][4].virt_text[1][1] == '✓ ')

  update('tool_call_update', { toolCallId = 'tc2', name = 'shell', kind = 'execute', title = 'Run tests', status = 'in_progress' })
  update('tool_call_update', { toolCallId = 'tc2', status = 'failed' })
  local found_err = false
  for _, m in ipairs(api.nvim_buf_get_extmarks(chat_buf, tool_ns, 0, -1, { details = true })) do
    if m[4].hl_group == 'PlasmaToolError' and m[4].virt_text[1][1] == '✗ ' then found_err = true end
  end
  assert(found_err, 'failed tool extmark missing')

  update('plan_update', {
    plan = {
      type = 'items',
      planId = 'default',
      entries = {
        { content = 'Read files', priority = 'medium', status = 'completed' },
        { content = 'Implement handler', priority = 'medium', status = 'in_progress' },
        { content = 'Run tests', priority = 'medium', status = 'pending' },
      },
    },
  })
  local pt = live_text()
  assert(pt:find('Plan 1/3', 1, true) and pt:find('Implement handler', 1, true) and pt:find('✓ Read files', 1, true) and pt:find('○ Run tests', 1, true), pt)

  update('subagent_update', { sessionId = 'sub1', title = 'Audit tests', state = { state = 'running' } })
  assert(live_text():find('Audit tests', 1, true), live_text())
  update('subagent_update', { sessionId = 'sub1', title = 'Audit tests', state = { state = 'idle', stopReason = 'end_turn' } })
  assert(not live_text():find('Audit tests', 1, true), live_text())

  update('usage_update', { used = 30720, size = 128000, cost = { amount = 0.02, currency = 'USD' } })
  assert(status.state(src_buf).context_pct == 24)
  api.nvim_win_set_width(chat_win, 100)
  update('compaction_update', { compactionId = 'c1', status = 'in_progress' })
  assert(vim.endswith(vim.wo[chat_win].winbar, '· Compacting'), vim.wo[chat_win].winbar)
  assert(vim.wo[chat_win].winbar:find('24%%', 1, true), vim.wo[chat_win].winbar)
  update('compaction_update', { compactionId = 'c1', status = 'completed' })
  assert(table.concat(api.nvim_buf_get_lines(chat_buf, 0, -1, false), '\n'):find('%[Context compacted%]'))

  update('agent_message_chunk', {
    messageId = 'm1',
    content = {
      type = 'text',
      text = 'Check `src.lua:4` and `' .. outside_file .. ':1`\n```lua\nlocal a = 1\nlocal b = 2\n```\nDone.',
    },
  })
  update('state_update', { state = 'idle', stopReason = 'end_turn' })
  assert(#fn.timer_info() == 0, 'timer leaked after turn end')
  assert(status.text(src_buf) == '· Plasma · claude-sonnet-4', status.text(src_buf))
  assert(#api.nvim_buf_get_extmarks(src_buf, beacon_ns, 0, -1, {}) == 0, 'source beacon did not clear')
  assert(api.nvim_buf_get_changedtick(src_buf) == src_tick)
  assert(status_events >= 3, 'PlasmaStatusChanged did not fire')

  local code_ns = api.nvim_get_namespaces()['plasma-markdown-code']
  assert(code_ns and #api.nvim_buf_get_extmarks(chat_buf, code_ns, 0, -1, {}) >= 2, 'markdown code bars missing')
  assert(#api.nvim_buf_get_extmarks(chat_buf, chrome_ns, 0, -1, {}) >= 2, 'chrome extmarks missing')

  update('plan_removed', { planId = 'default' })
  assert(#api.nvim_buf_get_extmarks(chat_buf, live_ns, 0, -1, {}) == 0, 'plan did not clear on plan_removed')

  chat.ask({ args = 'second turn' })
  reply({})
  update('agent_message_chunk', { messageId = 'm2', content = { type = 'text', text = 'Second reply body' } })
  update('state_update', { state = 'idle', stopReason = 'end_turn' })

  api.nvim_set_current_win(chat_win)
  local chat_lines = api.nvim_buf_get_lines(chat_buf, 0, -1, false)
  local code_row, ref_row, out_col, plasma_rows = nil, nil, nil, {}
  for idx, l in ipairs(chat_lines) do
    if l == 'local a = 1' then code_row = idx end
    if l:find('src.lua:4', 1, true) then
      ref_row = idx
      out_col = l:find(outside_file, 1, true) - 1
    end
    if l == 'Plasma:' then plasma_rows[#plasma_rows + 1] = idx end
  end
  assert(code_row and ref_row and out_col and #plasma_rows == 2)

  api.nvim_win_set_cursor(chat_win, { code_row, 0 })
  api.nvim_feedkeys('gy', 'mx', false)
  assert(fn.getreg('"') == 'local a = 1\nlocal b = 2', vim.inspect(fn.getreg('"')))

  api.nvim_win_set_cursor(chat_win, { plasma_rows[2] + 1, 0 })
  api.nvim_feedkeys('gy', 'mx', false)
  assert(fn.getreg('"') == 'Second reply body', vim.inspect(fn.getreg('"')))

  api.nvim_win_set_cursor(chat_win, { plasma_rows[2] + 1, 0 })
  api.nvim_feedkeys('[[', 'mx', false)
  assert(api.nvim_win_get_cursor(chat_win)[1] == plasma_rows[2])
  api.nvim_feedkeys('[[', 'mx', false)
  assert(api.nvim_win_get_cursor(chat_win)[1] == plasma_rows[1])
  api.nvim_feedkeys(']]', 'mx', false)
  assert(api.nvim_win_get_cursor(chat_win)[1] == plasma_rows[2])

  api.nvim_win_set_cursor(chat_win, { ref_row, out_col })
  api.nvim_feedkeys('gf', 'mx', false)
  assert(api.nvim_get_current_win() == chat_win, 'outside-root file reference was accepted')
  assert(fn.bufnr(outside_file) == -1, 'outside-root file was loaded')

  local ref_col = chat_lines[ref_row]:find('src.lua:4', 1, true) - 1
  api.nvim_win_set_cursor(chat_win, { ref_row, ref_col })
  api.nvim_feedkeys(vim.keycode('<CR>'), 'mx', false)
  assert(api.nvim_get_current_win() == src_win and api.nvim_win_get_cursor(src_win)[1] == 4)

  local editor_ns = api.nvim_get_namespaces()['plasma-editor']
  local rev = api.nvim_buf_get_extmarks(src_buf, editor_ns, 0, -1, { details = true })
  assert(#rev == 1 and rev[1][4].hl_group == 'PlasmaReveal' and rev[1][4].sign_text:find('▎', 1, true))
  assert(vim.wait(1000, function()
    local cur = api.nvim_buf_get_extmarks(src_buf, editor_ns, 0, -1, { details = true })
    return #cur == 1 and cur[1][4].hl_group == 'PlasmaRevealSoft'
  end), 'highlight did not settle to PlasmaRevealSoft')
  api.nvim_win_set_cursor(src_win, { 1, 0 })
  api.nvim_exec_autocmds('CursorMoved', { buffer = src_buf })
  assert(#api.nvim_buf_get_extmarks(src_buf, editor_ns, 0, -1, {}) == 0, 'highlight did not clear on CursorMoved')

  api.nvim_set_current_win(chat_win)
  api.nvim_win_set_cursor(chat_win, { 1, 0 })
  api.nvim_feedkeys(vim.keycode('<CR>') .. 'typed' .. vim.keycode('<Esc>'), 'mx', false)
  assert(api.nvim_get_current_win() == chat_win and fn.prompt_getinput(chat_buf) == 'typed', vim.inspect(fn.prompt_getinput(chat_buf)))
  api.nvim_feedkeys('q', 'mx', false)
  assert(#fn.win_findbuf(chat_buf) == 0, 'q did not hide chat window')
  assert(status.state(src_buf).connected, 'q killed live session')

  vim.cmd.PlasmaToggle()
  assert(#fn.win_findbuf(chat_buf) == 1, 'PlasmaToggle did not restore chat')
  vim.cmd.stopinsert()
  vim.cmd.PlasmaToggle()
  assert(#fn.win_findbuf(chat_buf) == 0, 'PlasmaToggle did not hide chat')
  vim.cmd.PlasmaToggle()
  vim.cmd.stopinsert()

  chat.ask({ args = '/thoughts' })
  assert(table.concat(api.nvim_buf_get_lines(chat_buf, 0, -1, false), '\n'):find('%[Live thoughts hidden%]'))
  chat.ask({ args = '/thoughts' })
  assert(table.concat(api.nvim_buf_get_lines(chat_buf, 0, -1, false), '\n'):find('%[Live thoughts shown%]'))

  chat.ask({ args = '/clear' })
  assert(#fn.timer_info() == 0, 'timer leaked after /clear')
  local after_clear = table.concat(api.nvim_buf_get_lines(chat_buf, 0, -1, false), '\n')
  assert(not after_clear:find('Second reply body', 1, true), after_clear)
  assert(after_clear:find('Pairing in ', 1, true), after_clear)
  assert(status.state(src_buf).context_pct == nil)

  api.nvim_set_current_win(src_win)
  chat.ask({ args = 'after clear' })
  reply({ protocolVersion = 2 })
  reply({
    sessionId = 's2',
    configOptions = {
      { type = 'select', configId = 'model', currentValue = 'openai/gpt-5', options = { { value = 'openai/gpt-5' }, { value = 'openai/gpt-5-mini' } } },
    },
  })
  reply({})
  receive({ method = 'session/update', params = { sessionId = 's2', update = { sessionUpdate = 'state_update', state = 'idle', stopReason = 'end_turn' } } })
  assert(table.concat(api.nvim_buf_get_lines(chat_buf, 0, -1, false), '\n'):find('You: after clear', 1, true))

  chat_win = fn.bufwinid(chat_buf)
  local before_events = status_events
  chat.ask({ args = '/models openai/gpt-5-mini' })
  assert(request.method == 'session/set_config_option')
  reply({
    configOptions = {
      { type = 'select', configId = 'model', currentValue = 'openai/gpt-5-mini', options = { { value = 'openai/gpt-5' }, { value = 'openai/gpt-5-mini' } } },
    },
  })
  assert(status.state(src_buf).model == 'gpt-5-mini')
  assert(status_events > before_events, 'PlasmaStatusChanged did not fire after model update')
  assert(vim.wo[chat_win].winbar:find('gpt-5-mini', 1, true), vim.wo[chat_win].winbar)

  api.nvim_set_current_win(src_win)
  local sent_inline
  local orig_ask = chat.ask
  chat.ask = function(opts) sent_inline = opts end
  vim.cmd('2,3PlasmaAsk')
  local float_win = api.nvim_get_current_win()
  local cfg = api.nvim_win_get_config(float_win)
  local title_str = type(cfg.title) == 'table' and cfg.title[1][1] or tostring(cfg.title)
  local footer_str = type(cfg.footer) == 'table' and cfg.footer[1][1] or tostring(cfg.footer)
  assert(title_str:find('src.lua:2–3', 1, true), title_str)
  assert(footer_str:find('gpt-5-mini', 1, true), footer_str)
  assert(vim.wo[float_win].winhighlight:find('FloatBorder:PlasmaBorder', 1, true))

  api.nvim_feedkeys('iline1' .. vim.keycode('<C-j>') .. 'line2' .. vim.keycode('<C-j>') .. 'line3' .. vim.keycode('<S-CR>') .. 'line4' .. vim.keycode('<C-j>') .. 'line5', 'mx', false)
  assert(api.nvim_win_get_config(float_win).height == 4, tostring(api.nvim_win_get_config(float_win).height))
  api.nvim_feedkeys(vim.keycode('<CR>'), 'mx', false)
  assert(sent_inline and sent_inline.args == 'line1\nline2\nline3\nline4\nline5', vim.inspect(sent_inline))

  vim.cmd.PlasmaAsk()
  local float2 = api.nvim_get_current_win()
  api.nvim_feedkeys('idraft' .. vim.keycode('<Up>'), 'mx', false)
  local recalled = table.concat(api.nvim_buf_get_lines(api.nvim_win_get_buf(float2), 0, -1, false), '\n')
  assert(recalled == 'line1\nline2\nline3\nline4\nline5', vim.inspect(recalled))
  assert(api.nvim_win_get_config(float2).height == 4)
  api.nvim_feedkeys('A' .. vim.keycode('<Down>'), 'mx', false)
  local restored = table.concat(api.nvim_buf_get_lines(api.nvim_win_get_buf(float2), 0, -1, false), '\n')
  assert(restored == 'draft', vim.inspect(restored))
  assert(api.nvim_win_get_config(float2).height == 1)
  api.nvim_feedkeys(vim.keycode('<Esc>'), 'mx', false)
  chat.ask = orig_ask

  api.nvim_exec_autocmds('VimLeavePre', {})
  assert(#fn.timer_info() == 0, 'timer leaked at exit')
  print('Plasma UI, ACP v2, animations and ergonomics test passed')
end

local ok, err = xpcall(run_tests, debug.traceback)
fn.delete(root, 'rf')
fn.delete(outside_dir, 'rf')
if not ok then api.nvim_err_writeln(err); vim.cmd('cquit 1') end
