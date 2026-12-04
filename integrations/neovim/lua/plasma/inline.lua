local api, fn = vim.api, vim.fn
local ui = require('plasma.ui')
local status = require('plasma.status')
local history = {}

local function context_label(source, buf, opts)
  local path = api.nvim_buf_get_name(buf)
  local cwd = vim.uv.fs_realpath(fn.getcwd()) or fn.getcwd()
  local root = path ~= '' and (vim.fs.root(path, '.git') or cwd) or cwd
  local name = path == '' and '[unnamed]' or (vim.fs.relpath(root, path) or vim.fs.basename(path)):gsub('%c', '?')
  if opts.range and opts.range > 0 then
    return ('%s:%d–%d'):format(name, opts.line1, opts.line2)
  end
  return ('%s:%d'):format(name, api.nvim_win_get_cursor(source)[1])
end

return function(opts)
  opts = opts or {}
  local source, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
  if vim.bo[buf].buftype ~= '' then return vim.notify('Open a code file to ask from the cursor') end
  local input = api.nvim_create_buf(false, true)
  vim.bo[input].bufhidden = 'wipe'
  local max_w = math.max(1, math.min(vim.o.columns - 4, api.nvim_win_get_width(source) - 4))
  local width = math.min(68, math.max(math.min(24, max_w), max_w))
  local title = ' Plasma · ' .. ui.truncate(context_label(source, buf, opts), math.max(10, width - 14)) .. ' '
  local st = status.state(buf)
  local model = st and st.model and st.model ~= '' and st.model or nil
  local footer_limit = math.max(10, width - 4)
  local footer_text = model and ('Enter: send · Esc: cancel · ' .. model) or 'Enter: send · Esc: cancel'
  if fn.strdisplaywidth(footer_text) > footer_limit then
    local compact = model and ('↵ send · Esc · ' .. model) or '↵ send · Esc'
    if fn.strdisplaywidth(compact) <= footer_limit then
      footer_text = compact
    elseif model then
      footer_text = ui.truncate('↵ · ' .. model, footer_limit)
    else
      footer_text = ui.truncate(compact, footer_limit)
    end
  end
  local footer = ' ' .. footer_text .. ' '
  local height = 1
  local win = api.nvim_open_win(input, true, {
    relative = 'cursor', row = 1, col = 0, width = width, height = height, style = 'minimal',
    border = 'rounded', title = title, title_pos = 'left', footer = footer, footer_pos = 'right',
  })
  vim.wo[win].winhighlight = 'FloatBorder:PlasmaBorder,FloatTitle:PlasmaAccent,FloatFooter:PlasmaMuted'
  vim.wo[win].wrap = true
  vim.wo[win].linebreak = true

  local function resize()
    if not api.nvim_win_is_valid(win) or not api.nvim_buf_is_valid(input) then return end
    local next_height = math.max(1, math.min(4, api.nvim_buf_line_count(input)))
    if next_height ~= height then
      height = next_height
      api.nvim_win_set_config(win, { height = height })
    end
  end

  local index, draft = nil, nil
  local function recall(step)
    if #history == 0 or (not index and step > 0) then return false end
    if not index then draft = table.concat(api.nvim_buf_get_lines(input, 0, -1, false), '\n') end
    index = math.max(1, (index or #history + 1) + step)
    local text = history[index] or draft
    if not history[index] then index, draft = nil, nil end
    local lines = vim.split(text, '\n', { plain = true })
    api.nvim_buf_set_lines(input, 0, -1, false, lines)
    resize()
    api.nvim_win_set_cursor(win, { #lines, #lines[#lines] })
    return true
  end

  local function insert_newline()
    local pos = api.nvim_win_get_cursor(win)
    local r, c = pos[1] - 1, pos[2]
    api.nvim_buf_set_text(input, r, c, r, c, { '', '' })
    resize()
    api.nvim_win_set_cursor(win, { r + 2, 0 })
  end

  local function close()
    vim.cmd.stopinsert()
    if api.nvim_win_is_valid(win) then api.nvim_win_close(win, true) end
  end

  api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI' }, {
    buffer = input,
    callback = resize,
  })
  vim.keymap.set({ 'n', 'i' }, '<Esc>', close, { buffer = input })
  vim.keymap.set('i', '<S-CR>', insert_newline, { buffer = input, desc = 'Insert newline in Plasma prompt' })
  vim.keymap.set('i', '<C-j>', insert_newline, { buffer = input, desc = 'Insert newline in Plasma prompt' })
  vim.keymap.set('i', '<Up>', function()
    if api.nvim_win_get_cursor(win)[1] == 1 and recall(-1) then return end
    api.nvim_feedkeys(vim.keycode('<Up>'), 'n', false)
  end, { buffer = input, desc = 'Previous inline Plasma prompt' })
  vim.keymap.set('i', '<Down>', function()
    if api.nvim_win_get_cursor(win)[1] == api.nvim_buf_line_count(input) and recall(1) then return end
    api.nvim_feedkeys(vim.keycode('<Down>'), 'n', false)
  end, { buffer = input, desc = 'Next inline Plasma prompt or draft' })
  vim.keymap.set({ 'n', 'i' }, '<CR>', function()
    local text = vim.trim(table.concat(api.nvim_buf_get_lines(input, 0, -1, false), '\n'))
    close()
    if text == '' or not api.nvim_win_is_valid(source) or api.nvim_win_get_buf(source) ~= buf then return end
    if history[#history] ~= text then
      history[#history + 1] = text
      if #history > 50 then table.remove(history, 1) end
    end
    api.nvim_set_current_win(source)
    opts.args = text
    require('plasma.chat').ask(opts)
  end, { buffer = input })
  api.nvim_create_autocmd('WinLeave', { buffer = input, once = true, callback = function()
    vim.schedule(function() if api.nvim_win_is_valid(win) then api.nvim_win_close(win, true) end end)
  end })
  vim.cmd.startinsert()
end
