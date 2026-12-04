local config = vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(arg[0], ':p')))
vim.opt.runtimepath:prepend(config)
vim.cmd.runtime('plugin/plasma.lua')
local api, source, sent = vim.api, vim.api.nvim_get_current_win(), nil
api.nvim_buf_set_lines(0, 0, -1, false, { 'one', 'two', 'three' })
package.loaded['plasma.chat'] = { ask = function(opts)
  assert(api.nvim_get_current_win() == source)
  sent = opts
end }
vim.cmd('2,3PlasmaAsk')
assert(api.nvim_win_get_config(0).relative ~= '')
api.nvim_buf_set_lines(0, 0, -1, false, { 'Explain this' })
vim.fn.maparg('<CR>', 'i', false, true).callback()
assert(sent.args == 'Explain this' and sent.line1 == 2 and sent.line2 == 3)
sent = nil
vim.cmd.PlasmaAsk()
vim.fn.maparg('<Esc>', 'i', false, true).callback()
assert(sent == nil and api.nvim_get_current_win() == source)
assert(vim.deep_equal(api.nvim_buf_get_lines(0, 0, -1, false), { 'one', 'two', 'three' }))
local function keys(text) api.nvim_feedkeys(vim.keycode(text), 'mx', false) end
for _, open in ipairs({ '<D-k>', 'i<D-k>', 'ggVj<D-k>', [[ggVj\a]] }) do
  sent = nil
  keys(open .. 'question<CR>')
  assert(sent and sent.args == 'question', open .. ': ' .. vim.inspect(sent))
  if open:find('V') then assert(sent.line1 == 1 and sent.line2 == 2) end
end
print('Inline prompt send/cancel and shortcuts passed')
