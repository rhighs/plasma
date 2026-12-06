local M = {}
local api, uv = vim.api, vim.uv
local ns = api.nvim_create_namespace('plasma-editor')
local last
local reveals = {}
require('plasma.ui')

local function close_timer(timer)
  if timer and not timer:is_closing() then
    timer:stop()
    timer:close()
  end
end

local function clear_reveal(buf)
  local state = reveals[buf]
  if not state then return end
  reveals[buf] = nil
  close_timer(state.timer)
  if state.au then pcall(api.nvim_del_autocmd, state.au) end
  if state.unload_au then pcall(api.nvim_del_autocmd, state.unload_au) end
  if api.nvim_buf_is_valid(buf) then
    api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  end
end

function M.reveal(buf, first, final, badge)
  if not api.nvim_buf_is_valid(buf) then return end
  clear_reveal(buf)
  local count = api.nvim_buf_line_count(buf)
  if count == 0 then return end
  first = math.max(1, math.min(first, count))
  final = math.max(first, math.min(final or first, count))
  local tag = badge or ' ← Plasma'
  local mark = api.nvim_buf_set_extmark(buf, ns, first - 1, 0, {
    end_row = final, end_col = 0, hl_group = 'PlasmaReveal', hl_eol = true, priority = 250,
    sign_text = '▎', sign_hl_group = 'PlasmaAccent',
    virt_text = { { tag, 'PlasmaSourceBeacon' } }, virt_text_pos = 'eol',
  })
  local timer = uv.new_timer()
  local state = { mark = mark, timer = timer, first = first, final = final, tag = tag }
  reveals[buf] = state
  state.unload_au = api.nvim_create_autocmd({ 'BufUnload', 'BufWipeout' }, {
    buffer = buf,
    once = true,
    callback = function()
      if reveals[buf] == state then clear_reveal(buf) end
    end,
  })
  timer:start(450, 0, vim.schedule_wrap(function()
    close_timer(timer)
    if reveals[buf] ~= state or not api.nvim_buf_is_valid(buf) then return end
    local cur_count = api.nvim_buf_line_count(buf)
    if cur_count == 0 then clear_reveal(buf); return end
    local s_row = math.max(1, math.min(state.first, cur_count))
    local e_row = math.max(s_row, math.min(state.final, cur_count))
    pcall(api.nvim_buf_set_extmark, buf, ns, s_row - 1, 0, {
      id = state.mark,
      end_row = e_row, end_col = 0, hl_group = 'PlasmaRevealSoft', hl_eol = true, priority = 250,
      sign_text = '▎', sign_hl_group = 'PlasmaMuted',
      virt_text = { { state.tag, 'PlasmaMuted' } }, virt_text_pos = 'eol',
    })
  end))
  vim.schedule(function()
    if reveals[buf] ~= state or not api.nvim_buf_is_valid(buf) then return end
    state.au = api.nvim_create_autocmd('CursorMoved', {
      buffer = buf,
      once = true,
      callback = function()
        if reveals[buf] == state then clear_reveal(buf) end
      end,
    })
  end)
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
api.nvim_create_autocmd('VimLeavePre', { callback = function()
  for buf in pairs(reveals) do clear_reveal(buf) end
end })

local function absolute(path)
  return path:sub(1, 1) == '/' or (vim.fn.has('win32') == 1 and
    (path:match('^%a:[/\\]') or path:sub(1, 2) == '\\\\'))
end

function M.resolve(root, path)
  if type(root) ~= 'string' or root:find('%z') or not absolute(root) then return nil end
  if type(path) ~= 'string' or #path == 0 or #path > 4096 or path:find('%z') then return nil end
  local real_root = uv.fs_realpath(root)
  if not real_root then return nil end
  if not absolute(path) then path = real_root .. '/' .. path end
  local real = uv.fs_realpath(path)
  if not real or (uv.fs_stat(real) or {}).type ~= 'file' then return nil end
  if vim.fn.has('win32') == 1 then real_root, real = real_root:gsub('\\', '/'), real:gsub('\\', '/') end
  if not vim.startswith(real, real_root:gsub('/$', '') .. '/') then return nil end
  return real
end

return M
