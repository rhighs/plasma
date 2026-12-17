vim.opt.runtimepath:prepend(vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(arg[0], ':p'))))
local api, fn = vim.api, vim.fn
local chat = require('plasma.chat')
local src = api.nvim_get_current_win()
vim.wo[src][0].winbar = 'Source'
local job, request
fn.jobstart = function(_, opts) job = opts; return 42 end
fn.chanclose, fn.jobstop = function() end, function() end
api.nvim_chan_send = function(_, line) request = vim.json.decode(line) end
local function receive(msg) job.on_stdout(42, { vim.json.encode(msg), '' }) end
local function reply(result) receive({ id = request.id, result = result }) end
local function update(kind, fields)
  fields.sessionUpdate = kind
  receive({ method = 'session/update', params = { sessionId = 's', update = fields } })
end
local function tool(id, status, fields)
  update('tool_call_update', vim.tbl_extend('force', fields or {}, { toolCallId = id, status = status }))
end
local function ask() chat.ask({ args = 'test' }) end
ask()
local win = assert(vim.iter(api.nvim_list_wins()):find(function(w) return w ~= src end))
local buf = api.nvim_win_get_buf(win)
local function expect(label)
  assert(vim.endswith(vim.wo[win].winbar, '· ' .. label), vim.wo[win].winbar)
  assert(api.nvim_get_current_win() == src and vim.wo[src].winbar == 'Source')
end
local function tool_hl(title)
  for _, m in ipairs(api.nvim_buf_get_extmarks(buf, -1, 0, -1, { details = true })) do
    local line = api.nvim_buf_get_lines(buf, m[2], m[2] + 1, false)[1] or ''
    if m[4].hl_group and line:find('[' .. title .. ']', 1, true) then return m[4].hl_group end
  end
end
local function stopped() assert(#fn.timer_info() == 0, 'timer left running') end
expect('Connecting')
assert(request.method == 'initialize' and vim.deep_equal(request.params.capabilities, vim.empty_dict()))
reply({ protocolVersion = 2 })
assert(request.method == 'session/new' and vim.deep_equal(request.params.mcpServers, {}))
reply({ sessionId = 's' })
assert(request.method == 'session/prompt' and request.params.prompt[1].text:find('No live editor tools'))
reply({})
receive({ method = 'session/request_permission', id = 'approval', params = { sessionId = 's' } })
assert(request.id == 'approval' and request.error.code == -32601 and request.result == nil)
assert(table.concat(api.nvim_buf_get_lines(buf, 0, -1, false), '\n'):find('No permission was granted'))
update('state_update', { state = 'running' }); expect('Thinking')
api.nvim_set_current_win(win)
api.nvim_feedkeys('Aunfinished draft' .. api.nvim_replace_termcodes('<Esc>', true, false, true), 'nx', false)
api.nvim_set_current_win(src)
local draft = fn.prompt_getinput(buf)
assert(draft == 'unfinished draft', vim.inspect(draft))
local tick, frame = api.nvim_buf_get_changedtick(buf), vim.wo[win].winbar
assert(vim.wait(1000, function() return vim.wo[win].winbar ~= frame end), 'no animation')
assert(api.nvim_buf_get_changedtick(buf) == tick)
tool('r', 'pending', { name = 'read', kind = 'read', title = 'Read file' }); expect('Reading')
tool('e', 'pending', { name = 'edit', kind = 'edit', title = 'Edit file' }); expect('Editing')
tool('e', 'in_progress', { title = 'Edit file' }); expect('Editing')
tool('e', 'completed'); expect('Reading')
tool('e', 'completed'); expect('Reading')
tool('r', 'failed'); expect('Thinking')
tool('s', 'pending', { name = 'find', kind = 'search', title = 'Find files' }); expect('Searching')
tool('s', 'completed'); expect('Thinking')
local transcript = table.concat(api.nvim_buf_get_lines(buf, 0, -1, false), '\n')
assert(select(2, transcript:gsub('%[Edit file%]', '')) == 1, transcript)
update('agent_message_chunk', { messageId = 'm', content = { type = 'text', text = 'ok' } }); expect('Replying')
tool('b', 'in_progress', { name = 'bash', kind = 'execute', title = 'Background shell' })
update('state_update', { state = 'idle', stopReason = 'end_turn' }); expect('Ready'); stopped()
assert(tool_hl('Background shell') == 'PlasmaToolRunning', tostring(tool_hl('Background shell')))
assert(fn.prompt_getinput(buf) == draft)
ask(); tool('c', 'in_progress', { name = 'bash', kind = 'execute', title = 'Cancelled shell' })
chat.cancel(); expect('Cancelling')
update('state_update', { state = 'idle', stopReason = 'cancelled' }); expect('Cancelled'); stopped()
assert(tool_hl('Cancelled shell') == 'PlasmaToolError', tostring(tool_hl('Cancelled shell')))
update('state_update', { state = 'idle' }); expect('Cancelled')
ask(); tool('f', 'in_progress', { name = 'bash', kind = 'execute', title = 'Failed shell' })
update('state_update', { state = 'idle', stopReason = 'error', error = { message = 'oops' } }); expect('Error'); stopped()
assert(tool_hl('Failed shell') == 'PlasmaToolError', tostring(tool_hl('Failed shell')))
ask(); job.on_exit(42, 1); expect('Error'); stopped()
ask(); api.nvim_buf_delete(buf, { force = true }); stopped()
ask(); api.nvim_exec_autocmds('VimLeavePre', {}); stopped()
print('Plasma chat activity test passed')
