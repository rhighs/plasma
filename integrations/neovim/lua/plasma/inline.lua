local api = vim.api

return function(opts)
  local source, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
  if vim.bo[buf].buftype ~= '' then return vim.notify('Open a code file to ask from the cursor') end
  local input = api.nvim_create_buf(false, true)
  vim.bo[input].bufhidden = 'wipe'
  local width = math.min(64, math.max(1, api.nvim_win_get_width(source) - 4))
  local win = api.nvim_open_win(input, true, {
    relative = 'cursor', row = 1, col = 0, width = width, height = 1, style = 'minimal',
    border = 'rounded', title = ' Ask Plasma ', footer = ' Enter: send · Esc: cancel ',
  })
  local function close()
    vim.cmd.stopinsert()
    api.nvim_win_close(win, true)
  end
  vim.keymap.set({ 'n', 'i' }, '<Esc>', close, { buffer = input })
  vim.keymap.set({ 'n', 'i' }, '<CR>', function()
    local text = vim.trim(table.concat(api.nvim_buf_get_lines(input, 0, -1, false), '\n'))
    close()
    if text == '' or not api.nvim_win_is_valid(source) or api.nvim_win_get_buf(source) ~= buf then return end
    api.nvim_set_current_win(source)
    opts.args = text
    require('plasma.chat').ask(opts)
  end, { buffer = input })
  api.nvim_create_autocmd('WinLeave', { buffer = input, once = true, callback = function()
    vim.schedule(function() if api.nvim_win_is_valid(win) then api.nvim_win_close(win, true) end end)
  end })
  vim.cmd.startinsert()
end
