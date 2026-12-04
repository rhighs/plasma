local config = vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(arg[0], ':p')))
vim.opt.runtimepath:prepend(config)
local actions = require('plasma.actions')
local selection, sent
package.loaded['plasma.chat'] = { ask = function(opts) sent = opts end }
actions.pick = function(items, _, accept) selection = function() accept(items[4]) end end
actions.open({ range = 2, line1 = 3, line2 = 8 })
selection()
assert(sent.args:match('test') and sent.line1 == 3 and sent.line2 == 8)
sent = nil
actions.open({})
vim.api.nvim_set_current_buf(vim.api.nvim_create_buf(true, false))
selection()
assert(not sent, 'stale source window accepted an action')
print('Plasma actions passed')
