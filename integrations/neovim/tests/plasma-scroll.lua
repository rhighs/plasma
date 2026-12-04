local child = vim.fn.jobstart({ vim.v.progpath, '--clean', '-i', 'NONE', '--embed', '--headless' }, { rpc = true })
local function rpc(method, ...) return vim.rpcrequest(child, method, ...) end
local function run(code, ...) return rpc('nvim_exec_lua', code, { ... }) end
local function keys(input) rpc('nvim_input', input) end
local function wheel(direction) rpc('nvim_input_mouse', 'wheel', direction, '', 0, 3, 5) end
local function expect(code) assert(vim.wait(1000, function() return run('return ' .. code) end, 10), code) end

local ok, err = xpcall(function()
  run([[
    vim.opt.rtp:prepend(...)
    a, f, scroll = vim.api, vim.fn, require('plasma.scroll')
    win, buf = a.nvim_get_current_win(), a.nvim_get_current_buf()
    vim.bo.buftype, vim.bo.bufhidden = 'prompt', 'hide'
    vim.wo.wrap, vim.wo.smoothscroll = true, true
    scroll.setup(buf)
    f.prompt_setprompt(buf, '> ')
    function append(lines)
      local v = scroll.capture(buf)
      f.prompt_appendbuf(buf, lines)
      scroll.restore(v)
    end
    vim.cmd.startinsert()
  ]], vim.fs.dirname(vim.fs.dirname(vim.fs.abspath(debug.getinfo(1, 'S').source:sub(2)))))
  keys('my draft<Left><Left>')
  expect("f.prompt_getinput(buf) == 'my draft' and f.col('.') == 9")
  run('append(f.range(1, 150))')
  expect("f.line('w$') == f.line('$') and f.col('.') == 9 and f.mode() == 'i'")

  wheel('up')
  expect("f.mode() == 'n' and f.line('w$') < f.line('$')")
  run('saved = f.winsaveview(); append(f.range(1, 80))')
  expect('vim.deep_equal(saved, f.winsaveview())')
  keys('<C-b>')
  expect('f.winsaveview().topline < saved.topline')
  keys('<C-f>')
  expect('f.winsaveview().topline >= saved.topline - 1')
  keys('G')
  expect("f.line('w$') == f.line('$')")
  wheel('up')
  expect("f.line('w$') < f.line('$')")
  wheel('down')
  expect("f.line('w$') == f.line('$')")
  run("append({ '', string.rep('x', 10000), '' })")
  expect("f.line('w$') == f.line('$') and f.winsaveview().skipcol > 0")

  wheel('up')
  expect("f.line('w$') < f.line('$') and f.winsaveview().skipcol > 0")
  run([[
    saved = f.winsaveview()
    local v = scroll.capture(buf)
    local row = saved.topline - 1
    a.nvim_buf_set_text(buf, row, 10000, row, 10000, { string.rep('y', 8000) })
    scroll.restore(v)
  ]])
  expect('vim.deep_equal(saved, f.winsaveview())')
  keys('<CR>!')
  expect("f.mode() == 'i' and f.prompt_getinput(buf) == 'my draft!' and f.line('.') == f.line('$')")
  keys('<Esc>')
  expect("f.mode() == 'n'")

  run([[
    vim.cmd.split(); reader = a.nvim_get_current_win(); vim.cmd('normal! 40Gzt')
    saved = f.winsaveview(); a.nvim_set_current_win(win); vim.cmd('normal! G')
    append(f.range(1, 120))
  ]])
  expect("a.nvim_get_current_win() == win and f.line('w$') == f.line('$')")
  expect('vim.deep_equal(saved, a.nvim_win_call(reader, f.winsaveview))')
  run([[
    vim.cmd.tabnew(); source = a.nvim_get_current_win()
    append(f.range(1, 12))
    assert(a.nvim_get_current_win() == source)
    assert(vim.deep_equal(saved, a.nvim_win_call(reader, f.winsaveview)))
    local v = scroll.capture(buf)
    a.nvim_win_close(reader, true); a.nvim_win_close(win, true)
    scroll.restore(v); append({ 'hidden' })
    assert(a.nvim_get_current_win() == source and #f.win_findbuf(buf) == 0)
    a.nvim_win_set_buf(source, buf); vim.wo.smoothscroll = true
    a.nvim_buf_set_text(buf, f.line('$') - 1, 2, f.line('$') - 1, 2, { string.rep('z', 8000) })
    vim.cmd('normal! G0zt'); saved = f.winsaveview()
    append({ 'new row', '' })
    saved.lnum, saved.topline = saved.lnum + 1, saved.topline + 1
    assert(vim.deep_equal(saved, f.winsaveview()), 'keep place within a wrapped draft')
  ]])
end, debug.traceback)
vim.fn.jobstop(child)
assert(ok, err)
print('plasma scroll OK')
