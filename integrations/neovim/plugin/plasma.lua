vim.api.nvim_create_user_command('Plasma', function(opts)
  require('plasma.chat').ask(opts)
end, { nargs = '*', range = true, desc = 'Pair with Plasma in this editor' })

vim.api.nvim_create_user_command('PlasmaToggle', function()
  require('plasma.chat').toggle()
end, { desc = 'Toggle the Plasma chat window' })

vim.api.nvim_create_user_command('PlasmaActions', function(opts)
  require('plasma.actions').open(opts)
end, { range = true, desc = 'Browse Plasma actions' })
vim.keymap.set('n', '<leader>m', '<Cmd>PlasmaActions<CR>', { desc = 'Plasma actions' })
vim.keymap.set('x', '<leader>m', ":<C-u>'<,'>PlasmaActions<CR>", { silent = true, desc = 'Plasma actions for selection' })

vim.api.nvim_create_user_command('PlasmaCancel', function()
  require('plasma.chat').cancel()
end, { desc = 'Stop the current Plasma answer' })

vim.api.nvim_create_user_command('PlasmaAsk', function(opts)
  require('plasma.inline')(opts)
end, { range = true, desc = 'Ask Plasma at the cursor' })

vim.keymap.set({ 'n', 'i' }, '<D-k>', '<Cmd>PlasmaAsk<CR>', { desc = 'Ask Plasma at the cursor' })
vim.keymap.set('x', '<D-k>', ":<C-u>'<,'>PlasmaAsk<CR>", { silent = true, desc = 'Ask Plasma about this selection' })
vim.keymap.set('n', '<leader>a', '<Cmd>PlasmaAsk<CR>', { desc = 'Ask Plasma at the cursor' })
vim.keymap.set('x', '<leader>a', ":<C-u>'<,'>PlasmaAsk<CR>", { silent = true, desc = 'Ask Plasma about this selection' })
vim.keymap.set('n', '<leader>p', '<Cmd>Plasma<CR>', { desc = 'Ask Plasma' })
vim.keymap.set('x', '<leader>p', ":<C-u>'<,'>Plasma<CR>", { silent = true, desc = 'Ask Plasma about these lines' })
