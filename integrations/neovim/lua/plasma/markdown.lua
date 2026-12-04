local M = {}
local api, ts = vim.api, vim.treesitter
local code_ns = api.nvim_create_namespace('plasma-markdown-code')
require('plasma.ui')

local extra = {
  markdown = [[
    (atx_heading [(atx_h1_marker) (atx_h2_marker) (atx_h3_marker)
      (atx_h4_marker) (atx_h5_marker) (atx_h6_marker)] @conceal (#set! conceal ""))
  ]],
  markdown_inline = [[
    (inline_link ["[" "]" "(" ")" (link_destination) (link_title)] @conceal (#set! conceal ""))
  ]],
}

local function start(buf)
  local parser = ts.get_parser(buf, 'markdown')
  if not parser then return end
  local queries = {}
  for lang, suffix in pairs(extra) do
    if ts.language.add(lang) then
      local parts = {}
      for _, path in ipairs(ts.query.get_files(lang, 'highlights')) do
        vim.list_extend(parts, vim.fn.readfile(path))
      end
      parts[#parts + 1] = suffix
      queries[lang] = table.concat(parts, '\n')
      ts.query.parse(lang, queries[lang])
    end
  end
  ts.highlighter.new(parser, { queries = queries })
  return parser
end

local function decorate_code(buf, start_row, end_row)
  if not api.nvim_buf_is_valid(buf) or end_row <= start_row then return end
  api.nvim_buf_clear_namespace(buf, code_ns, start_row, end_row)
  local lines = api.nvim_buf_get_lines(buf, start_row, end_row, false)
  local fence_char, fence_len
  for idx, line in ipairs(lines) do
    if not fence_char then
      local marker = line:match('^%s*(```+)') or line:match('^%s*(~~~+)')
      if marker then
        fence_char, fence_len = marker:sub(1, 1), #marker
      end
    else
      local closing = line:match('^%s*([' .. fence_char .. ']+)%s*$')
      if closing and #closing >= fence_len then
        fence_char, fence_len = nil, nil
      else
        api.nvim_buf_set_extmark(buf, code_ns, start_row + idx - 1, 0, {
          virt_text = { { '▎ ', 'PlasmaCodeBar' } },
          virt_text_pos = 'inline',
          right_gravity = false,
          priority = 120,
        })
      end
    end
  end
end

function M.window(win)
  vim.wo[win].conceallevel = 2
  vim.wo[win].concealcursor = 'nvic'
end

function M.clear(s)
  if s.buf and api.nvim_buf_is_valid(s.buf) then
    api.nvim_buf_clear_namespace(s.buf, code_ns, 0, -1)
  end
  s.markdown_ranges = nil
  if s.markdown_parser then
    pcall(function() s.markdown_parser:set_included_regions({}) end)
  end
end

function M.append(s, text, fresh)
  local buf = s.buf
  if not api.nvim_buf_is_loaded(buf) or text == '' then return end
  local ranges = s.markdown_ranges
  if not ranges then
    ranges = {}
    s.markdown_ranges = ranges
    local ok, parser = pcall(start, buf)
    if ok then s.markdown_parser = parser end
  end
  local lines = vim.split(text, '\n', { plain = true })
  if not s.markdown_parser then vim.fn.prompt_appendbuf(buf, lines); return end

  if fresh or #ranges == 0 then
    vim.fn.prompt_appendbuf(buf, { '', '' })
    local row = api.nvim_buf_get_mark(buf, ':')[1] - 3
    ranges[#ranges + 1] = { { row, 0, row + 1, 0 } }
  end
  local range = ranges[#ranges][1]
  local row = range[3] - 1
  local col = #api.nvim_buf_get_lines(buf, row, row + 1, true)[1]
  api.nvim_buf_set_text(buf, row, col, row, col, lines)
  range[3] = row + #lines
  s.markdown_parser:set_included_regions(vim.deepcopy(ranges))
  s.markdown_parser:parse(true)
  decorate_code(buf, range[1], range[3])
end

return M
