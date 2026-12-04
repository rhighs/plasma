local api, fn = vim.api, vim.fn

return function(buf)
  local entries, index, draft = {}, nil, nil
  local function recall(step)
    if #entries == 0 or (not index and step > 0) then return end
    if not index then draft = fn.prompt_getinput(buf) end
    index = math.max(1, (index or #entries + 1) + step)
    local text = entries[index] or draft
    if not entries[index] then index, draft = nil, nil end
    local start = api.nvim_buf_get_mark(buf, ':')
    local last = api.nvim_buf_line_count(buf)
    local tail = api.nvim_buf_get_lines(buf, last - 1, last, true)[1]
    local lines = vim.split(text, '\n', { plain = true })
    api.nvim_buf_set_text(buf, start[1] - 1, start[2], last - 1, #tail, lines)
    api.nvim_buf_set_mark(buf, ':', start[1], start[2], {})
    api.nvim_win_set_cursor(0, { start[1] + #lines - 1, #lines[#lines] + (#lines == 1 and start[2] or 0) })
  end
  for key, step in pairs({ ['<Up>'] = -1, ['<Down>'] = 1 }) do
    vim.keymap.set('i', key, function() recall(step) end, {
      buffer = buf, desc = step < 0 and 'Previous Plasma prompt' or 'Next Plasma prompt or draft',
    })
  end
  return function(text, from_prompt)
    if from_prompt then index, draft = nil, nil end
    if entries[#entries] ~= text then entries[#entries + 1] = text end
    if #entries > 100 then
      table.remove(entries, 1)
      if index then index = math.max(1, index - 1) end
    end
  end
end
