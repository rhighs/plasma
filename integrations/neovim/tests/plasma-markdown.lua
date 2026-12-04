vim.opt.runtimepath:prepend(vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, 'S').source:sub(2))))
local md = require('plasma.markdown')
local api, fn, ts = vim.api, vim.fn, vim.treesitter
local buf = api.nvim_create_buf(false, true)
api.nvim_set_current_buf(buf)
vim.bo[buf].buftype = 'prompt'
fn.prompt_setprompt(buf, 'You: ')
fn.prompt_appendbuf(buf, { '# transcript header', 'Plasma:', '' })
md.window(0)
local s = { buf = buf }
local function type_keys(keys)
  api.nvim_feedkeys(api.nvim_replace_termcodes(keys, true, false, true), 'nx', false)
end
local function captures(row, col)
  return ts.get_captures_at_pos(buf, row, col)
end
local function has(row, col, name, lang)
  for _, c in ipairs(captures(row, col)) do
    if c.capture == name and (not lang or c.lang == lang) then return true end
  end
end

type_keys('A**draft**<S-CR>[keep](url)<Esc>')
local draft = fn.prompt_getinput(buf)
assert(draft == '**draft**\n[keep](url)', vim.inspect(draft))
md.append(s, '## H', true)
md.append(s, 'éading\n- *yes* [link](https://site) **bold**\n```lua\nlocal x=1\n```', false)
fn.prompt_appendbuf(buf, { '', '### raw tool notice', 'Plasma:', '' })
s.markdown_parser:parse(true)
assert(has(2, 4, 'markup.heading.2') and #captures(0, 0) == 0 and #captures(8, 0) == 0)
md.append(s, '*another reply*', true)
s.markdown_parser:parse(true)
assert(has(2, 0, 'conceal') and has(2, 4, 'markup.heading.2'))
assert(has(3, 0, 'markup.list') and has(3, 3, 'markup.italic') and has(3, 31, 'markup.strong'))
assert(has(3, 9, 'markup.link.label') and has(3, 15, 'conceal'))
if ts.language.add('lua') then assert(has(5, 0, 'keyword', 'lua')) end

local input = api.nvim_buf_get_mark(buf, ':')[1] - 1
assert(#captures(0, 0) == 0 and #captures(8, 0) == 0)
assert(has(10, 2, 'markup.italic') and #captures(input, 5) == 0 and #captures(input + 1, 0) == 0)
assert(fn.prompt_getinput(buf) == draft)
type_keys('A!<Esc>')
assert(fn.prompt_getinput(buf) == draft .. '!')

vim.cmd.redraw()
local screen = {}
for row = 1, vim.o.lines do
  local line = {}
  for col = 1, vim.o.columns do line[col] = fn.screenstring(row, col) end
  screen[row] = table.concat(line)
end
local visible = table.concat(screen, '\n')
for _, text in ipairs({ 'Héading', '- yes link bold', 'local x=1', '### raw tool notice', 'You: **draft**', '[keep](url)!' }) do
  assert(visible:find(text, 1, true), visible)
end
for _, text in ipairs({ '## Héading', 'https://site', '```' }) do assert(not visible:find(text, 1, true), visible) end

local get = ts.get_parser
ts.get_parser = function() error('missing parser') end
md.append({ buf = buf }, '*plain fallback*', true)
ts.get_parser = get
assert(vim.tbl_contains(api.nvim_buf_get_lines(buf, 0, -1, false), '*plain fallback*'))
assert(fn.prompt_getinput(buf) == draft .. '!')
print('Plasma prompt-buffer Markdown passed')
