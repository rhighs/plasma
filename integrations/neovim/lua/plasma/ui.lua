local M = {}
local api, fn = vim.api, vim.fn

M.frames = { '⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏' }
M.still = { Ready = '·', Cancelled = '×', Error = '!' }

local highlights = {
  PlasmaAccent = { default = true, link = 'Special' },
  PlasmaUser = { default = true, link = 'Identifier' },
  PlasmaAssistant = { default = true, link = 'Function' },
  PlasmaMuted = { default = true, link = 'Comment' },
  PlasmaToolRunning = { default = true, link = 'DiagnosticInfo' },
  PlasmaToolDone = { default = true, link = 'DiagnosticOk' },
  PlasmaToolError = { default = true, link = 'DiagnosticError' },
  PlasmaThought = { default = true, link = 'Comment' },
  PlasmaPlanActive = { default = true, link = 'DiagnosticWarn' },
  PlasmaPlanDone = { default = true, link = 'DiagnosticOk' },
  PlasmaBorder = { default = true, link = 'FloatBorder' },
  PlasmaRule = { default = true, link = 'WinSeparator' },
  PlasmaReveal = { default = true, link = 'Search' },
  PlasmaRevealSoft = { default = true, link = 'CursorLine' },
  PlasmaSourceBeacon = { default = true, link = 'DiagnosticInfo' },
  PlasmaCodeBar = { default = true, link = 'Comment' },
}

local augroup

local function apply_highlights()
  for name, spec in pairs(highlights) do
    api.nvim_set_hl(0, name, spec)
  end
end

function M.setup()
  apply_highlights()
  if not augroup then
    augroup = api.nvim_create_augroup('plasma-ui', { clear = true })
    api.nvim_create_autocmd('ColorScheme', {
      group = augroup,
      callback = apply_highlights,
    })
  end
end

function M.activity_hl(label)
  if label == 'Error' then return 'PlasmaToolError' end
  if label == 'Cancelling' or label == 'Cancelled' or label == 'Compacting' then return 'PlasmaPlanActive' end
  if label == 'Ready' then return 'PlasmaToolDone' end
  return 'PlasmaToolRunning'
end

function M.format_elapsed(ms)
  if type(ms) ~= 'number' or ms < 100 then return nil end
  if ms < 60000 then return ('%.1fs'):format(ms / 1000) end
  local secs = math.floor(ms / 1000)
  return ('%dm%02ds'):format(math.floor(secs / 60), secs % 60)
end

function M.context_pct(usage)
  if type(usage) ~= 'table' or type(usage.used) ~= 'number' or type(usage.size) ~= 'number' or usage.size <= 0 then
    return nil
  end
  return math.min(100, math.max(0, math.floor((usage.used / usage.size) * 100 + 0.5)))
end

function M.format_percent(used, size)
  local pct = M.context_pct({ used = used, size = size })
  if not pct then return nil end
  return ('%d%%'):format(pct)
end

function M.pct_hl(pct)
  if not pct then return 'PlasmaMuted' end
  if pct >= 95 then return 'PlasmaToolError' end
  if pct >= 80 then return 'PlasmaPlanActive' end
  return 'PlasmaMuted'
end

function M.truncate(text, limit)
  if type(text) ~= 'string' then return '' end
  local clean = vim.trim(text:gsub('[%c]+', ' '):gsub('%s+', ' '))
  if not limit or limit <= 1 or fn.strchars(clean) <= limit then return clean end
  return fn.strcharpart(clean, 0, limit - 1) .. '…'
end

function M.escape_status(text)
  return (text or ''):gsub('%%', '%%%%')
end

M.setup()

return M
