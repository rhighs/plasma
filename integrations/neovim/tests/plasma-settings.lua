local root = vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, 'S').source:sub(2)))
vim.opt.runtimepath:prepend(root)
local settings = require('plasma.settings')
local function eq(a, b) assert(vim.deep_equal(a, b), vim.inspect(a) .. ' ~= ' .. vim.inspect(b)) end
local s = { sid = 's1' }
local model = { type = 'select', configId = 'model', currentValue = 'p/a', options = {
  { groupId = 'p', options = { { value = 'p/a' }, { value = 'p/b' } } },
} }
local effort = { type = 'select', configId = 'thought_level', currentValue = 'low', options = {
  { value = 'low' }, { value = 'high' },
} }
local params, reply, message, choose, choices, format
local function command(key, value)
  params, message = nil, nil
  settings.command(s, key, value, function(session, method, args, cb)
    eq(session, s); eq(method, 'session/set_config_option'); params, reply = args, cb
  end, function(session, text) eq(session, s); message = text end)
end
vim.ui.select = function(items, opts, cb) choices, format, choose = items, opts.format_item, cb end
settings.update(s, { model, effort })
eq(settings.summary(s), 'model: p/a · effort: low')
command('model'); eq(choices, { 'p/a', 'p/b' }); eq(format('p/a'), 'p/a (current)')
choose(nil); eq(params, nil)
choose('p/b'); eq(params, { sessionId = 's1', configId = 'model', type = 'id', value = 'p/b' })
assert(s.setting_pending); command('effort', 'high'); eq(params, nil)
reply(nil, { message = 'rejected' }); assert(message:match('rejected')); eq(s.setting_pending, nil)
command('effort', '  high  '); eq(params, { sessionId = 's1', configId = 'thought_level', type = 'id', value = 'high' })
eq(effort.currentValue, 'low'); local updated = vim.deepcopy(effort); updated.currentValue = 'high'
reply({ configOptions = { model, updated } }); eq(settings.summary(s), 'model: p/a · effort: high')
command('effort', 'invalid'); eq(params, nil); assert(message:match('Unknown effort'))
command('effort'); eq(choices, { 'low', 'high' }); settings.update(s, { model }); choose('low'); eq(params, nil)
command('effort'); assert(message:match('does not expose effort')); eq(settings.summary(s), 'model: p/a')
local many = vim.deepcopy(model)
for _, v in ipairs({ 'p/c', 'p/d', 'p/e' }) do table.insert(many.options[1].options, { value = v }) end
many.currentValue = 'p/e'; settings.update(s, { many, effort })
command('model'); eq(choices, { 'p/e', 'p/a', 'p/b', 'p/c' })
vim.g.plasma_models = { 'p/b', 'missing' }; command('model'); eq(choices, { 'p/b' })
command('model', 'p/e'); eq(params, nil); assert(message:match('Unknown model'))
settings.menu(s, function() error('unexpected change') end, function() end)
eq(choices[1].key, 'model'); eq(choices[2].key, 'effort'); choose(choices[2]); eq(choices, { 'low', 'high' })
vim.g.plasma_models = nil
settings.update(s, nil); eq(settings.summary(s), '')
print('plasma-settings OK')
