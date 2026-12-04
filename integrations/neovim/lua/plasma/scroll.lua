local M = {}
local api, fn = vim.api, vim.fn

function M.capture(buf)
  local last = api.nvim_buf_line_count(buf)
  local snapshot = { buf = buf, last = last, draft = api.nvim_buf_get_mark(buf, ':')[1], windows = {} }
  for _, win in ipairs(fn.win_findbuf(buf)) do
    snapshot.windows[win] = api.nvim_win_call(win, function()
      local view = fn.winsaveview()
      view.follow = fn.line('w$') == last and (not vim.wo.wrap
        or fn.screenpos(win, last, math.max(1, fn.col({ last, '$' }) - 1)).row ~= 0)
      return view
    end)
  end
  return snapshot
end

function M.restore(snapshot)
  for win, view in pairs(snapshot.windows) do
    if api.nvim_win_is_valid(win) and api.nvim_win_get_buf(win) == snapshot.buf then
      api.nvim_win_call(win, function()
        local last = api.nvim_buf_line_count(snapshot.buf)
        local function shifted(row)
          if snapshot.draft > 0 and row >= snapshot.draft then return row + last - snapshot.last end
          return row
        end
        if view.follow then
          if snapshot.draft > 0 and view.lnum >= snapshot.draft then
            api.nvim_win_set_cursor(win, { shifted(view.lnum), view.col })
          else
            api.nvim_win_set_cursor(win, { last, 0 })
          end
        else
          view.lnum, view.topline = shifted(view.lnum), shifted(view.topline)
          fn.winrestview(view)
        end
      end)
    end
  end
end

function M.setup(buf)
  vim.keymap.set('n', '<CR>', 'GA', { buffer = buf, desc = 'Edit end of Plasma draft' })
  vim.keymap.set('i', '<ScrollWheelUp>', '<Esc><ScrollWheelUp>', { buffer = buf, desc = 'Read Plasma history' })
end

return M
