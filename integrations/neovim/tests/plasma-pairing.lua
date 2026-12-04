vim.opt.runtimepath:prepend(vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, 'S').source:sub(2))))
local api, fn = vim.api, vim.fn
local messages, job = {}, nil
fn.jobstart = function(_, opts) job = opts; return 123 end
fn.jobstop = function() return 1 end
api.nvim_chan_send = function(_, line)
  messages[#messages + 1] = vim.json.decode(line)
  return #line
end
local function reply(result)
  job.on_stdout(123, { vim.json.encode({ id = messages[#messages].id, result = result }), '' })
end
local function finish()
  reply({})
  job.on_stdout(123, { vim.json.encode({ method = 'session/update', params = {
    sessionId = 'test', update = { sessionUpdate = 'state_update', state = 'idle', stopReason = 'end_turn' },
  } }), '' })
end
local function keys(text) api.nvim_feedkeys(vim.keycode(text), 'mx', false) end
local function contents(buf) return table.concat(api.nvim_buf_get_lines(buf, 0, -1, false), '\n') end
local function has(s, needle) assert(s:find(needle, 1, true), needle .. ' not found in ' .. s:sub(1, 1800)) end
local function prompt() return messages[#messages].params.prompt[1].text end
local chat = require('plasma.chat')
local source = api.nvim_get_current_win()
local root = fn.getcwd()
vim.cmd.edit(fn.fnameescape(root .. '/pairing-example.lua'))
local file = api.nvim_get_current_buf()
local name = api.nvim_buf_get_name(file)
local relative = vim.fs.relpath(vim.fs.root(file, { '.git' }) or root, name)
api.nvim_buf_set_lines(file, 0, -1, false, { 'secret one', 'secret two', 'three' })
chat.ask({ range = 2, line1 = 1, line2 = 2 })
local panel, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
reply({ protocolVersion = 2 }); reply({ sessionId = 'test' })
keys('Afirst<S-CR>question<CR>')
has(prompt(), 'Selection: ' .. relative .. ':1–2\nsecret one\nsecret two')
assert(not contents(buf):find('secret', 1, true))
finish()
api.nvim_set_current_win(source)
api.nvim_win_set_cursor(source, { 3, 0 })
api.nvim_set_current_win(panel)
keys('Asecond<CR>')
has(prompt(), 'File: ' .. relative .. ':3'); has(contents(buf), 'File: ' .. relative .. ':3')
assert(not prompt():find('secret', 1, true))
finish()
keys('Alocal<S-CR>draft é<S-CR><Up>'); assert(fn.prompt_getinput(buf) == 'second')
keys('A<Up><Up>'); assert(fn.prompt_getinput(buf) == 'first\nquestion', vim.inspect({ fn.prompt_getinput(buf), contents(buf), api.nvim_buf_get_mark(buf, ':') }))
keys('A<Down><Down><Down>'); assert(fn.prompt_getinput(buf) == 'local\ndraft é\n')
local before = contents(buf)
api.nvim_set_current_win(source)
api.nvim_buf_set_lines(file, 0, -1, false, { ('x'):rep(70000) })
chat.ask({ args = 'large', range = 2, line1 = 1, line2 = 1 })
has(prompt(), 'Text omitted'); assert(#prompt() < 2048 and api.nvim_get_current_win() == source)
assert(fn.prompt_getinput(buf) == 'local\ndraft é\n'); finish()
assert(#contents(buf) - #before < 256)
assert(fn.maparg('<Up>', 'i') == '')
print('Plasma pairing context, history and draft restoration passed')
