local M = {}
local api, fn = vim.api, vim.fn

local function file_tree(root)
  if fn.exists(':NERDTree') == 2 and fn.exists('g:NERDTreeCreator.CreateTabTree') == 1 then
    api.nvim_call_dict_function('g:NERDTreeCreator', 'CreateTabTree', { root })
    return 'NERDTree'
  end
  if fn.exists(':NvimTreeOpen') == 2 then
    local tree = require('nvim-tree.api').tree
    tree.open({ path = root })
    tree.change_root(root)
    return 'nvim-tree'
  end
  assert(fn.exists(':Explore') == 2, 'no file tree available (NERDTree, nvim-tree or netrw)')
  for _, win in ipairs(api.nvim_tabpage_list_wins(0)) do
    local buf = api.nvim_win_get_buf(win)
    if vim.bo[buf].filetype == 'netrw' and vim.b[buf].netrw_curdir == root then return 'netrw' end
  end
  vim.cmd.vnew()
  local win = api.nvim_get_current_win()
  vim.w.netrw_liststyle = 3
  local ok, err = pcall(fn['netrw#LocalBrowseCheck'], root)
  if not ok or vim.bo.filetype ~= 'netrw' then
    api.nvim_win_close(win, false)
    error(err or 'netrw did not open the project')
  end
  return 'netrw'
end

function M.call(name, args, win, root)
  for key in pairs(args) do
    assert(name == 'split' and key == 'direction', 'unknown layout argument')
  end
  if name == 'split' then
    local direction = args.direction
    assert(direction == 'horizontal' or direction == 'vertical', 'expected horizontal or vertical')
    local active = api.nvim_get_current_win()
    local split = api.nvim_win_call(win, function()
      if direction == 'horizontal' then vim.cmd.split() else vim.cmd.vsplit() end
      return api.nvim_get_current_win()
    end)
    if active == win then api.nvim_set_current_win(split) end
    return { direction = direction, winid = split, bufnr = api.nvim_win_get_buf(split) }, split
  elseif name == 'file_tree' then
    local provider = api.nvim_win_call(win, function() return file_tree(root) end)
    return { provider = provider, root = root }
  elseif name == 'find_files' then
    assert(fn.exists(':Files') == 2, 'fzf.vim :Files is not available')
    local active = api.nvim_get_current_win()
    api.nvim_set_current_win(win)
    local ok, result = pcall(fn['fzf#vim#files'], root)
    if not ok or result == 0 then
      api.nvim_set_current_win(active)
      error(ok and 'fzf.vim did not open the project picker' or result)
    end
    return { provider = 'fzf.vim', root = root }
  end
  error('unknown layout tool')
end

return M
