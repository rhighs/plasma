local M = {}

function M.pick(items, opts, accept)
  if vim.fn.exists('*fzf#run') == 0 then return vim.ui.select(items, opts, accept) end
  local labels, lookup = {}, {}
  for _, item in ipairs(items) do
    local label = opts.format_item and opts.format_item(item) or item
    labels[#labels + 1], lookup[label] = label, item
  end
  vim.fn['fzf#run']({ source = labels, window = { width = 0.72, height = 0.48 },
    options = { '--no-multi', '--layout=reverse', '--prompt', opts.prompt .. ' ', '--header', 'Type to filter   Enter to choose   Esc to close' },
    sink = function(label) if lookup[label] then accept(lookup[label]) end end,
  })
end

function M.open(opts)
  local api = vim.api
  local win, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
  local actions = {
    { 'Ask a question', '' },
    { 'Explain this code', 'Explain this code using the editor context. Do not edit it.' },
    { 'Follow the callers', 'Trace the callers of this code and show me the relevant call site in a split. Do not edit.' },
    { 'Find related tests', 'Show me the most relevant test for this code in a split. Do not edit.' },
    { 'Settings: model and reasoning effort', '/settings' }, { 'Stop current reply', '/cancel' },
  }
  M.pick(actions, { prompt = 'Plasma actions:', format_item = function(a) return a[1] end }, function(a)
    if not a or not api.nvim_win_is_valid(win) or api.nvim_win_get_buf(win) ~= buf then return end
    api.nvim_set_current_win(win)
    if a[2] == '' and not vim.b[buf].plasma_chat then return require('plasma.inline')(opts) end
    require('plasma.chat').ask(vim.tbl_extend('force', opts, { args = a[2] }))
  end)
end

return M
