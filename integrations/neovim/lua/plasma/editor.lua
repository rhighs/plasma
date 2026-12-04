local M = {}
local api, uv = vim.api, vim.uv
local ns = api.nvim_create_namespace('plasma-editor')
local edit_ns = api.nvim_create_namespace('plasma-edit-feedback')
local last

local function mark_edit(buf, first, final, group, label)
  return api.nvim_buf_set_extmark(buf, edit_ns, first - 1, 0, {
    end_row = final, end_col = 0, hl_group = group, hl_eol = true, priority = 260,
    virt_text = { { label, group } }, virt_text_pos = 'eol',
  })
end

local function source(win)
  if not win or not api.nvim_win_is_valid(win) or vim.fn.win_gettype(win) ~= '' then return false end
  local buf = api.nvim_win_get_buf(win)
  return vim.bo[buf].buftype == '' and not vim.b[buf].plasma_chat
end

function M.track()
  local win = api.nvim_get_current_win()
  if source(win) then last = win end
  if source(last) and api.nvim_win_get_tabpage(last) == api.nvim_get_current_tabpage() then return last end
end

api.nvim_create_autocmd('WinLeave', { callback = function() M.track() end })

local function absolute(path)
  return path:sub(1, 1) == '/' or (vim.fn.has('win32') == 1 and
    (path:match('^%a:[/\\]') or path:sub(1, 2) == '\\\\'))
end

local function project_file(root, path, allow_new)
  assert(type(path) == 'string' and #path > 0 and #path <= 4096 and not path:find('%z'), 'invalid file path')
  if not absolute(path) then path = root .. '/' .. path end
  local real = uv.fs_realpath(path)
  if real then
    assert((uv.fs_stat(real) or {}).type == 'file', 'not a regular file')
  elseif allow_new then
    local _, _, err = uv.fs_lstat(path)
    local parent = uv.fs_realpath(vim.fs.dirname(path))
    if err == 'ENOENT' and parent then real = vim.fs.joinpath(parent, vim.fs.basename(path)) end
  end
  assert(real, 'file does not exist or cannot be resolved')
  if vim.fn.has('win32') == 1 then root, real = root:gsub('\\', '/'), real:gsub('\\', '/') end
  assert(vim.startswith(real, root:gsub('/$', '') .. '/'), 'file outside project')
  return real
end

local function line(n, count)
  assert(type(n) == 'number' and n % 1 == 0 and n >= 1 and n <= count, 'line outside buffer')
  return n
end

function M.call(name, args, root)
  assert(type(args) == 'table', 'expected tool arguments')
  assert(type(root) == 'string' and not root:find('%z') and absolute(root), 'expected absolute project root')
  root = uv.fs_realpath(root)
  assert(root and (uv.fs_stat(root) or {}).type == 'directory', 'invalid project root')
  local active, win, buf = api.nvim_get_current_win(), last, nil
  if name == 'context' and args.path then
    local target = project_file(root, args.path, true)
    buf = vim.fn.bufadd(target)
    assert(buf > 0, 'cannot load file')
    vim.fn.bufload(buf)
    vim.bo[buf].buflisted = true
  elseif name == 'edit' then
    buf = args.bufnr
  else
    M.track()
    win = last
    assert(source(win) and api.nvim_win_get_tabpage(win) == api.nvim_get_current_tabpage(), 'no source window; request context by path')
    buf = api.nvim_win_get_buf(win)
  end
  assert(type(buf) == 'number' and buf > 0 and api.nvim_buf_is_loaded(buf) and vim.bo[buf].buftype == '' and not vim.b[buf].plasma_chat,
    'not a loaded file buffer; request fresh context by path')
  local path

  if name == 'open' then
    local split = args.split or 'current'
    assert(split == 'current' or split == 'split' or split == 'vsplit', 'invalid split')
    path = project_file(root, args.path)
    local target = vim.fn.bufadd(path)
    assert(target > 0, 'cannot open file')
    if split == 'current' and target ~= buf then
      assert(not vim.bo[buf].modified and not vim.wo[win].winfixbuf, 'source is modified or fixed; use a split')
    end
    vim.fn.bufload(target)
    assert(api.nvim_buf_is_loaded(target) and vim.bo[target].buftype == '' and not vim.b[target].plasma_chat
      and project_file(root, api.nvim_buf_get_name(target)) == path, 'not a project file buffer')
    if args.line ~= nil then line(args.line, api.nvim_buf_line_count(target)) end
    vim.bo[target].buflisted = true
    if split == 'current' then
      api.nvim_win_set_buf(win, target)
    else
      win = api.nvim_open_win(target, active == win, { win = win, split = split == 'split' and 'below' or 'right' })
    end
    buf, last = target, win
    if args.line then api.nvim_win_set_cursor(win, { args.line, 0 }) end
  else
    path = project_file(root, api.nvim_buf_get_name(buf), true)
    if name == 'file_tree' or name == 'split' or name == 'find_files' then
      local info, next_win = require('plasma.layout').call(name, args, win, root)
      last = next_win or win
      return info
    end
  end

  local result = { path = path, bufnr = buf, changedtick = api.nvim_buf_get_changedtick(buf) }
  if name == 'open' then return result end
  local count = api.nvim_buf_line_count(buf)
  local first, final = args.start_line, args.end_line
  if name == 'context' then
    local visible = vim.fn.win_findbuf(buf)[1]
    local cursor = visible and api.nvim_win_get_cursor(visible) or { 1, 0 }
    if first == nil then
      first = final ~= nil and math.max(1, line(final, count) - 199) or math.max(1, cursor[1] - 99)
    end
    if final == nil then final = math.min(count, line(first, count) + 199) end
    result.cursor, result.line_count = { line = cursor[1], column = cursor[2] + 1 }, count
  end
  line(first, count)
  line(final, count)
  assert(first <= final, 'reversed line range')
  if name == 'context' then
    assert(final - first < 200, 'request at most 200 lines')
    assert(api.nvim_buf_get_offset(buf, final) - api.nvim_buf_get_offset(buf, first - 1) <= 65537,
      'context exceeds 64 KiB; request a smaller range')
    result.text = table.concat(api.nvim_buf_get_lines(buf, first - 1, final, true), '\n')
    assert(#result.text <= 65536, 'context exceeds 64 KiB')
    result.start_line, result.end_line = first, final
  elseif name == 'highlight' then
    api.nvim_buf_clear_namespace(buf, ns, 0, -1)
    api.nvim_buf_set_extmark(buf, ns, first - 1, 0, {
      end_row = final, end_col = 0, hl_group = 'Visual', hl_eol = true, priority = 250,
    })
    api.nvim_win_set_cursor(win, { first, 0 })
    api.nvim_win_call(win, function() vim.cmd('normal! zv') end)
  elseif name == 'edit' then
    assert(args.bufnr == buf and args.changedtick == result.changedtick, 'buffer changed; request fresh context')
    assert(vim.bo[buf].modifiable and not vim.bo[buf].readonly, 'buffer is not editable')
    local text = args.text
    assert(type(text) == 'string' and #text <= 131072 and not text:find('%z'), 'invalid replacement text')
    local lines = text == '' and {} or vim.split(text:gsub('\r\n', '\n'), '\n', { plain = true })
    if lines[#lines] == '' then table.remove(lines) end
    local before = mark_edit(buf, first, final, 'DiffChange', ' Plasma editing…')
    vim.cmd.redraw()
    local ok, err = pcall(api.nvim_buf_set_lines, buf, first - 1, final, true, lines)
    api.nvim_buf_del_extmark(buf, edit_ns, before)
    assert(ok, err)
    result.changedtick = api.nvim_buf_get_changedtick(buf)
    local anchor = math.min(first, api.nvim_buf_line_count(buf))
    local mark = mark_edit(buf, anchor, anchor + math.max(1, #lines) - 1,
      #lines == 0 and 'DiffDelete' or 'DiffAdd', #lines == 0 and ' Plasma deleted lines here' or ' Edited by Plasma')
    vim.defer_fn(function()
      if api.nvim_buf_is_valid(buf) then api.nvim_buf_del_extmark(buf, edit_ns, mark) end
    end, 1500)
  else
    error('unknown editor action')
  end
  return result
end

return M
