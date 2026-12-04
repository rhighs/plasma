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
  if fn.exists(':Neotree') == 2 then
    local ok, neotree = pcall(require, 'neo-tree.command')
    if ok and type(neotree.execute) == 'function' then
      neotree.execute({ action = 'show', source = 'filesystem', position = 'left', dir = root })
      return 'neo-tree'
    end
  end
  local ok_oil, oil = pcall(require, 'oil')
  if ok_oil and type(oil.open) == 'function' then
    for _, win in ipairs(api.nvim_tabpage_list_wins(0)) do
      local buf = api.nvim_win_get_buf(win)
      if vim.bo[buf].filetype == 'oil' then
        local dir = type(oil.get_current_dir) == 'function' and oil.get_current_dir(buf) or nil
        if dir and dir:gsub('/$', '') == root:gsub('/$', '') then return 'oil' end
      end
    end
    vim.cmd.vnew()
    oil.open(root)
    return 'oil'
  end
  assert(fn.exists(':Explore') == 2, 'no file tree available (NERDTree, nvim-tree, neo-tree, oil or netrw)')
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

local function find_files(win, root)
  local active = api.nvim_get_current_win()
  if fn.exists(':Files') == 2 then
    api.nvim_set_current_win(win)
    local ok, result = pcall(fn['fzf#vim#files'], root)
    if not ok or result == 0 then
      api.nvim_set_current_win(active)
      error(ok and 'fzf.vim did not open the project picker' or result)
    end
    return { provider = 'fzf.vim', root = root }
  end
  local ok_fzf, fzf = pcall(require, 'fzf-lua')
  if ok_fzf and type(fzf.files) == 'function' then
    api.nvim_set_current_win(win)
    local ok, err = pcall(fzf.files, { cwd = root })
    if not ok then
      api.nvim_set_current_win(active)
      error(err)
    end
    return { provider = 'fzf-lua', root = root }
  end
  local ok_tel, tb = pcall(require, 'telescope.builtin')
  if ok_tel and type(tb.find_files) == 'function' then
    api.nvim_set_current_win(win)
    local ok, err = pcall(tb.find_files, { cwd = root })
    if not ok then
      api.nvim_set_current_win(active)
      error(err)
    end
    return { provider = 'telescope', root = root }
  end
  local ok_snacks, snacks = pcall(require, 'snacks')
  if ok_snacks and type(snacks.picker) == 'table' and type(snacks.picker.files) == 'function' then
    api.nvim_set_current_win(win)
    local ok, err = pcall(snacks.picker.files, { cwd = root })
    if not ok then
      api.nvim_set_current_win(active)
      error(err)
    end
    return { provider = 'snacks', root = root }
  end
  error('no file finder available (fzf.vim, fzf-lua, telescope or snacks)')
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
    return find_files(win, root)
  end
  error('unknown layout tool')
end

return M
