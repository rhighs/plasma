local config = vim.fs.dirname(vim.fs.dirname(vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':p')))
vim.opt.runtimepath:prepend(config)
local api, fn = vim.api, vim.fn
local editor = require('plasma.editor')
local root = fn.tempname() .. ' project | literal'
fn.mkdir(root)
root = vim.uv.fs_realpath(root)
local file = root .. '/example.lua'
fn.writefile({ 'return 1' }, file)
vim.cmd.edit(fn.fnameescape(file))
editor.track()
local win, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
local function call(name, args) return editor.call(name, args or {}, root) end

local function check()
  for _, invalid in ipairs({ { 'split', {} }, { 'split', { direction = 'vertical | quit' } },
    { 'file_tree', { path = '/' } }, { 'find_files', { command = 'Files /' } } }) do
    assert(not pcall(call, unpack(invalid)))
  end
  assert(#api.nvim_tabpage_list_wins(0) == 1)
  for _, direction in ipairs({ 'horizontal', 'vertical' }) do
    local split = call('split', { direction = direction })
    assert(split.bufnr == buf and split.winid ~= win and api.nvim_get_current_win() == split.winid)
    assert(fn.winlayout()[1] == (direction == 'horizontal' and 'col' or 'row'))
    api.nvim_win_close(split.winid, false)
  end
  editor.track()
  vim.cmd.new()
  vim.b.plasma_chat = true
  local chat = api.nvim_get_current_win()
  local split = call('split', { direction = 'vertical' })
  assert(split.bufnr == buf and api.nvim_get_current_win() == chat)
  local tree = call('file_tree')
  assert(tree.root == root and api.nvim_get_current_win() == chat)
  local type_by_provider = { NERDTree = 'nerdtree', ['nvim-tree'] = 'NvimTree', netrw = 'netrw' }
  local trees = vim.tbl_filter(function(w) return vim.bo[api.nvim_win_get_buf(w)].filetype == type_by_provider[tree.provider] end,
    api.nvim_tabpage_list_wins(0))
  assert(#trees == 1 and api.nvim_win_get_buf(split.winid) == buf)
  api.nvim_win_call(trees[1], function()
    if tree.provider == 'NERDTree' then assert(fn.eval('b:NERDTree.root.path.str()') == root) end
    if tree.provider == 'netrw' then assert(vim.b.netrw_curdir == root) end
  end)
  local count = #api.nvim_tabpage_list_wins(0)
  assert(call('file_tree').provider == tree.provider and #api.nvim_tabpage_list_wins(0) == count)

  if fn.exists(':Files') == 2 then
    assert(call('find_files').root == root and vim.bo.filetype == 'fzf')
    assert(api.nvim_buf_get_name(0):find(root, 1, true), 'picker not at project root')
  else
    assert(not pcall(call, 'find_files') and api.nvim_get_current_win() == chat)
  end
  api.nvim_set_current_win(win)
  for _, name in ipairs({ 'file_tree', 'find_files', 'split' }) do
    assert(not pcall(editor.call, name, name == 'split' and { direction = 'vertical' } or {}, config), 'out-of-project source accepted')
  end
  print('Plasma layout passed: ' .. tree.provider)
end
local ok, err = xpcall(check, debug.traceback)
fn.delete(file)
fn.delete(root, 'd')
if not ok then api.nvim_err_writeln(err); vim.cmd('cquit 1') end
