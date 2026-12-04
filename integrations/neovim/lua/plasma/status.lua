local M = {}
local api = vim.api
local resolver

function M.register(fn)
  resolver = fn
end

function M.notify(data)
  pcall(api.nvim_exec_autocmds, 'User', {
    pattern = 'PlasmaStatusChanged',
    modeline = false,
    data = data,
  })
end

function M.state(buf)
  if not resolver then return nil end
  local target = buf
  if not target or target == 0 then target = api.nvim_get_current_buf() end
  if not api.nvim_buf_is_valid(target) then return nil end
  return resolver(target)
end

function M.text(buf)
  local st = M.state(buf)
  if not st then return '' end
  if st.active then
    return ('%s Plasma · %s'):format(st.frame, st.activity)
  end
  if st.connected and st.activity == 'Ready' and st.model and st.model ~= '' then
    return ('%s Plasma · %s'):format(st.frame, st.model)
  end
  return ('%s Plasma · %s'):format(st.frame, st.activity)
end

return M
