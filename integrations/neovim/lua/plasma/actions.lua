local M = {}

local function build_choices(items, opts)
  local labels, lookup = {}, {}
  for _, item in ipairs(items) do
    local label = opts.format_item and opts.format_item(item) or item
    labels[#labels + 1], lookup[label] = label, item
  end
  return labels, lookup
end

function M.pick(items, opts, accept)
  opts = opts or {}
  if vim.fn.exists('*fzf#run') == 1 then
    local labels, lookup = build_choices(items, opts)
    vim.fn['fzf#run']({ source = labels, window = { width = 0.72, height = 0.48 },
      options = { '--no-multi', '--layout=reverse', '--prompt', (opts.prompt or '') .. ' ', '--header', 'Type to filter   Enter to choose   Esc to close' },
      sink = function(label) if lookup[label] then accept(lookup[label]) end end,
    })
    return
  end
  local ok_fzf, fzf = pcall(require, 'fzf-lua')
  if ok_fzf and type(fzf.fzf_exec) == 'function' then
    local labels, lookup = build_choices(items, opts)
    fzf.fzf_exec(labels, {
      prompt = (opts.prompt or 'Plasma') .. ' ',
      actions = {
        default = function(selected)
          local label = selected and selected[1]
          if label and lookup[label] then accept(lookup[label]) end
        end,
      },
    })
    return
  end
  local ok_tel, pickers = pcall(require, 'telescope.pickers')
  local ok_find, finders = pcall(require, 'telescope.finders')
  local ok_conf, conf = pcall(require, 'telescope.config')
  local ok_act, t_actions = pcall(require, 'telescope.actions')
  local ok_st, action_state = pcall(require, 'telescope.actions.state')
  if ok_tel and ok_find and ok_conf and ok_act and ok_st then
    local labels, lookup = build_choices(items, opts)
    pickers.new({}, {
      prompt_title = (opts.prompt or 'Plasma'):gsub(':%s*$', ''),
      finder = finders.new_table({ results = labels }),
      sorter = conf.values.generic_sorter({}),
      attach_mappings = function(prompt_bufnr)
        t_actions.select_default:replace(function()
          t_actions.close(prompt_bufnr)
          local sel = action_state.get_selected_entry()
          if sel and lookup[sel[1]] then accept(lookup[sel[1]]) end
        end)
        return true
      end,
    }):find()
    return
  end
  return vim.ui.select(items, opts, accept)
end

function M.open(opts)
  opts = opts or {}
  local api = vim.api
  local win, buf = api.nvim_get_current_win(), api.nvim_get_current_buf()
  local actions = {
    { 'Ask a question', '' },
    { 'Explain this code', 'Explain this code using the editor context. Do not edit it.' },
    { 'Follow the callers', 'Trace the callers of this code and cite the path and line of the relevant call site. Do not edit.' },
    { 'Find related tests', 'Cite the path and line of the most relevant test for this code. Do not edit.' },
    { 'Settings: model and reasoning effort', '/settings' },
    { 'Stop current reply', '/cancel' },
    { 'Toggle chat', '__toggle__' },
    { 'New conversation', '/new' },
  }
  M.pick(actions, { prompt = 'Plasma actions:', format_item = function(a) return a[1] end }, function(a)
    if not a or not api.nvim_win_is_valid(win) or api.nvim_win_get_buf(win) ~= buf then return end
    api.nvim_set_current_win(win)
    if a[2] == '__toggle__' then
      local chat = require('plasma.chat')
      if chat.toggle then chat.toggle() end
      return
    end
    if a[2] == '' and not vim.b[buf].plasma_chat then return require('plasma.inline')(opts) end
    require('plasma.chat').ask(vim.tbl_extend('force', opts, { args = a[2] }))
  end)
end

return M
