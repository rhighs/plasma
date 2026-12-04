local config = vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(arg[0], ':p')))
vim.opt.runtimepath:prepend(config)
local root = vim.fn.tempname()
vim.fn.mkdir(root, 'p')
root = vim.uv.fs_realpath(root)
local file = root .. '/example.lua'
vim.fn.writefile({ 'return 1' }, file)
vim.cmd.edit(vim.fn.fnameescape(file))
require('plasma.editor').track()
local socket = vim.v.servername ~= '' and vim.v.servername or vim.fn.serverstart()
local bufnr = vim.api.nvim_get_current_buf()
local tick = vim.api.nvim_buf_get_changedtick(bufnr)
local lines = {}
local function request(id, method, params)
  lines[#lines + 1] = vim.json.encode({ jsonrpc = '2.0', id = id, method = method, params = params })
end
request(1, 'initialize', { protocolVersion = '2024-11-05', capabilities = vim.empty_dict(), clientInfo = { name = 'test', version = '1' } })
request(nil, 'notifications/initialized', vim.empty_dict())
request(2, 'tools/list', vim.empty_dict())
request(3, 'tools/call', { name = 'context', arguments = vim.empty_dict() })
local edit = { bufnr = bufnr, changedtick = tick, start_line = 1, end_line = 1, text = 'return 2' }
request(4, 'tools/call', { name = 'edit', arguments = edit })
request(5, 'tools/call', { name = 'edit', arguments = edit })
local result
vim.system({ vim.v.progpath, '-l', config .. '/plasma/mcp.lua', socket, root }, {
  stdin = table.concat(lines, '\n') .. '\n', text = true,
}, function(r) result = r end)
assert(vim.wait(10000, function() return result ~= nil end), 'MCP connection timed out')
assert(result.code == 0, result.stderr)
local replies = {}
for line in result.stdout:gmatch('[^\n]+') do
  local reply = vim.json.decode(line)
  replies[reply.id] = assert(reply.result, vim.inspect(reply))
end
assert(#replies[2].tools >= 4)
assert(vim.json.decode(replies[3].content[1].text).text == 'return 1')
assert(not replies[4].isError, vim.inspect(replies[4]))
assert(replies[5].isError, 'stale edit accepted')
assert(vim.api.nvim_buf_get_lines(bufnr, 0, 1, false)[1] == 'return 2')
assert(vim.fn.readfile(file)[1] == 'return 1', 'edit wrote to disk')
local ns = vim.api.nvim_get_namespaces()['plasma-edit-feedback']
assert(#vim.api.nvim_buf_get_extmarks(bufnr, ns, 0, -1, {}) == 1, 'edit feedback missing')
assert(vim.wait(2500, function() return #vim.api.nvim_buf_get_extmarks(bufnr, ns, 0, -1, {}) == 0 end), 'edit feedback did not clear')
local call = require('plasma.editor').call
local hidden = root .. '/hidden.lua'
vim.fn.writefile({ 'return 4' }, hidden)
local info = call('context', { path = 'hidden.lua' }, root)
local focus = vim.api.nvim_get_current_win()
assert(#vim.fn.win_findbuf(info.bufnr) == 0)
edit.bufnr, edit.changedtick, edit.text = info.bufnr, info.changedtick, 'return 5'
call('edit', edit, root)
assert(vim.api.nvim_get_current_win() == focus and vim.api.nvim_get_current_buf() == bufnr)
assert(vim.api.nvim_buf_get_lines(info.bufnr, 0, 1, false)[1] == 'return 5' and vim.fn.readfile(hidden)[1] == 'return 4')
assert(not pcall(call, 'edit', edit, root), 'stale background edit accepted')
print('Plasma editor MCP smoke test passed')
