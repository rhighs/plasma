local M = {}
local ids = { model = 'model', effort = 'thought_level' }

function M.update(s, options)
  s.settings = {}
  if not options then s.setting_pending = nil end
  for _, opt in ipairs(type(options) == 'table' and options or {}) do
    if type(opt) == 'table' and opt.type == 'select' and type(opt.configId) == 'string'
      and type(opt.options) == 'table' then
      s.settings[opt.configId] = opt
    end
  end
end

function M.summary(s)
  local parts = {}
  for _, key in ipairs({ 'model', 'effort' }) do
    local opt = (s.settings or {})[ids[key]]
    if opt and type(opt.currentValue) == 'string' then
      parts[#parts + 1] = key .. ': ' .. opt.currentValue
    end
  end
  return table.concat(parts, ' · ')
end

function M.menu(s, request, note)
  local rows = {}
  for _, key in ipairs({ 'model', 'effort' }) do
    local opt = (s.settings or {})[ids[key]]
    if opt then rows[#rows + 1] = { key = key, label = (key == 'model' and 'Model' or 'Reasoning effort') .. '   ' .. tostring(opt.currentValue) } end
  end
  if #rows == 0 then return note(s, 'No settings available for this session') end
  local sid = s.sid
  require('plasma.actions').pick(rows, { prompt = 'Settings:', format_item = function(row) return row.label end }, function(row)
    if row and sid == s.sid then
      M.command(s, row.key, '', request, note, function() M.menu(s, request, note) end)
    end
  end)
end

function M.command(s, key, value, request, note, back)
  local id, sid = ids[key], s.sid
  local opt = (s.settings or {})[id]
  if not sid or not opt then return note(s, 'Plasma does not expose ' .. key .. ' selection for this session') end
  local values = {}
  for _, group in ipairs(opt.options) do
    if type(group) == 'table' then
      for _, item in ipairs(type(group.options) == 'table' and group.options or { group }) do
        if type(item) == 'table' and type(item.value) == 'string' then values[#values + 1] = item.value end
      end
    end
  end
  if key == 'model' then
    local shortlist = {}
    local function add(v)
      if #shortlist < 4 and vim.list_contains(values, v) and not vim.list_contains(shortlist, v) then shortlist[#shortlist + 1] = v end
    end
    local allowed = vim.g.plasma_models or values
    if type(allowed) ~= 'table' or not vim.islist(allowed) then return note(s, 'plasma_models must be a list of model IDs') end
    if vim.list_contains(allowed, opt.currentValue) then add(opt.currentValue) end
    for _, v in ipairs(allowed) do add(v) end
    values = shortlist
  end
  if #values == 0 then return note(s, 'No available ' .. key .. ' matches your settings') end

  local function select(choice)
    if not choice or s.sid ~= sid then return end
    if s.settings[id] ~= opt then return note(s, 'Settings changed; choose ' .. key .. ' again') end
    if s.setting_pending or s.turn then return note(s, 'Plasma is busy; try again after it finishes') end
    if not vim.list_contains(values, choice) then
      return note(s, 'Unknown ' .. key .. ': ' .. choice .. '. Choose from: ' .. table.concat(values, ', '))
    end
    s.setting_pending = true
    request(s, 'session/set_config_option', { sessionId = sid, configId = id, type = 'id', value = choice }, function(result, err)
      if s.sid ~= sid then return end
      s.setting_pending = nil
      if err then
        local detail = type(err) == 'table' and (type(err.data) == 'string' and err.data or err.message) or err
        return note(s, 'Could not set ' .. key .. ': ' .. tostring(detail))
      end
      if type(result) ~= 'table' or type(result.configOptions) ~= 'table' then
        return note(s, 'Plasma did not return updated settings')
      end
      M.update(s, result.configOptions)
      note(s, M.summary(s))
      if back then vim.schedule(function() if s.sid == sid then back() end end) end
    end)
  end
  value = vim.trim(value or '')
  if value ~= '' then return select(value) end
  require('plasma.actions').pick(values, {
    prompt = (opt.name or key) .. ':',
    format_item = function(v) return v == opt.currentValue and (v .. ' (current)') or v end,
  }, select)
end

return M
