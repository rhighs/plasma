local server, root = arg[1], arg[2]
assert(server and server ~= '' and root and vim.fn.isabsolutepath(root) == 1, 'expected editor socket and absolute project root')

local line = { type = 'integer', minimum = 1 }
local function tool(name, description, properties, required)
  return { name = name, description = description, inputSchema = {
    type = 'object', properties = properties, required = required, additionalProperties = false,
  } }
end

local tools = {
  tool('context', 'Read a project file by path without displaying it, or omit path for the source window. Returns buffer number and changedtick for editing, including unsaved text. At most 200 lines and 64 KiB.',
    { path = { type = 'string', minLength = 1, maxLength = 4096 }, start_line = line, end_line = line }),
  tool('open', 'Open an existing project file, optionally at a 1-based line.', {
    path = { type = 'string', minLength = 1, maxLength = 4096 }, line = line,
    split = { type = 'string', enum = { 'current', 'split', 'vsplit' } },
  }, { 'path' }),
  tool('file_tree', 'Show the project root in the available file tree without changing focus.', vim.empty_dict()),
  tool('find_files', 'Open the interactive fzf.vim file picker at the project root.', vim.empty_dict()),
  tool('split', 'Split the current source buffer into two views.', {
    direction = { type = 'string', enum = { 'horizontal', 'vertical' } },
  }, { 'direction' }),
  tool('highlight', 'Highlight an inclusive range of source lines (1-based).',
    { start_line = line, end_line = line }, { 'start_line', 'end_line' }),
  tool('edit', 'Replace whole source lines (1-based, inclusive). Use bufnr and changedtick from context. Empty text deletes the range; replacement text is limited to 128 KiB.', {
    bufnr = line, changedtick = { type = 'integer', minimum = 0 }, start_line = line, end_line = line,
    text = { type = 'string', maxLength = 128 * 1024 },
  }, { 'bufnr', 'changedtick', 'start_line', 'end_line', 'text' }),
}

local function object(value)
  return type(value) == 'table' and not vim.islist(value)
end

local function validate(schema, args)
  if not object(args) then return 'arguments must be an object' end
  for _, key in ipairs(schema.required or {}) do
    if args[key] == nil then return 'missing argument: ' .. key end
  end
  for key, value in pairs(args) do
    local prop = schema.properties[key]
    if not prop then return 'unknown argument: ' .. key:sub(1, 80) end
    if prop.type == 'integer' then
      if type(value) ~= 'number' or value % 1 ~= 0 or value < prop.minimum or value > 2^53 - 1 then
        return key .. ' must be a safe integer >= ' .. prop.minimum
      end
    elseif type(value) ~= 'string' then
      return key .. ' must be a string'
    elseif prop.enum and not vim.tbl_contains(prop.enum, value) then
      return key .. ' must be one of: ' .. table.concat(prop.enum, ', ')
    elseif #value < (prop.minLength or 0) or (prop.maxLength and #value > prop.maxLength) then
      return key .. ' has an invalid byte length'
    end
  end
  if args.start_line and args.end_line and args.start_line > args.end_line then
    return 'end_line must be >= start_line'
  end
end

local channel
local function editor(name, args)
  if not channel then
    channel = vim.fn.sockconnect('pipe', server, { rpc = true })
    if channel == 0 then channel = nil; error('cannot connect to editor socket', 0) end
  end
  return vim.rpcrequest(channel, 'nvim_exec_lua', "return require('plasma.editor').call(...)", { name, args, root })
end

local function respond(id, result, code, message)
  local response = { jsonrpc = '2.0', id = id, result = result }
  if code then response.error = { code = code, message = message } end
  assert(io.stdout:write(vim.json.encode(response), '\n'))
  assert(io.stdout:flush())
end

local versions = { '2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05' }
local function dispatch(frame)
  local ok, req = pcall(vim.json.decode, frame)
  if not ok then return respond(vim.NIL, nil, -32700, 'Invalid JSON') end
  if not object(req) or req.jsonrpc ~= '2.0' or type(req.method) ~= 'string' then
    return respond(vim.NIL, nil, -32600, 'Invalid JSON-RPC request')
  end
  local id = req.id
  if id == nil then return end
  if type(id) ~= 'string' and (type(id) ~= 'number' or id % 1 ~= 0 or math.abs(id) > 2^53 - 1) then
    return respond(vim.NIL, nil, -32600, 'Invalid request id')
  end
  local params = req.params == nil and vim.empty_dict() or req.params
  if not object(params) then return respond(id, nil, -32602, 'params must be an object') end
  if req.method == 'initialize' then
    if type(params.protocolVersion) ~= 'string' then return respond(id, nil, -32602, 'missing protocolVersion') end
    return respond(id, {
      protocolVersion = vim.tbl_contains(versions, params.protocolVersion) and params.protocolVersion or versions[1],
      capabilities = { tools = vim.empty_dict() }, serverInfo = { name = 'plasma-editor', version = '1.0' },
    })
  elseif req.method == 'ping' then
    return respond(id, vim.empty_dict())
  elseif req.method == 'tools/list' then
    return respond(id, { tools = tools })
  elseif req.method == 'tools/call' then
    for _, spec in ipairs(tools) do
      if params.name == spec.name then
        local args = params.arguments == nil and vim.empty_dict() or params.arguments
        local err = validate(spec.inputSchema, args)
        if err then return respond(id, nil, -32602, err) end
        local success, value = pcall(editor, spec.name, args)
        local text = success and vim.json.encode(value) or tostring(value):sub(1, 2048)
        return respond(id, { content = { { type = 'text', text = text } }, isError = not success })
      end
    end
    return respond(id, nil, -32602, 'Unknown or missing tool name')
  end
  return respond(id, nil, -32601, 'Method not found')
end

local limit = 1024 * 1024
local parts, size, dropping = {}, 0, false
while true do
  local chunk = assert(vim.uv.fs_read(0, 16384, -1))
  if chunk == '' then break end
  local start = 1
  while start <= #chunk do
    local newline = chunk:find('\n', start, true)
    local last = newline and newline - 1 or #chunk
    if not dropping then
      size = size + last - start + 1
      if size > limit then
        parts, dropping = {}, true
        respond(vim.NIL, nil, -32600, 'Request exceeds 1 MiB')
      else
        parts[#parts + 1] = chunk:sub(start, last)
      end
    end
    if not newline then break end
    if not dropping then dispatch(table.concat(parts)) end
    parts, size, dropping = {}, 0, false
    start = newline + 1
  end
end
if size > 0 and not dropping then dispatch(table.concat(parts)) end
