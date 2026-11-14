export const meta = {
  name: 'sf-squads-plasma',
  description: 'Opt-in read-only squad with host-owned Endurance reports',
  phases: [{ title: 'Review' }],
}

const config = typeof args === 'string' ? JSON.parse(args) : args
const object = (v, keys, name) => {
  if (!v || typeof v !== 'object' || Array.isArray(v) || Object.keys(v).some((k) => !keys.includes(k)))
    throw new Error(`Invalid ${name}: unsupported fields`)
}
const text = (v, name) => {
  if (typeof v !== 'string' || !v.trim()) throw new Error(`Invalid ${name}`)
}
const id = (v, name) => {
  text(v, name)
  if (!/^[A-Za-z0-9_-]{1,60}$/.test(v)) throw new Error(`Invalid ${name}`)
}
object(config, ['run_id', 'trace', 'mission', 'title', 'mode', 'report', 'roles', 'steps'], 'args')
if (config.mode !== 'read-only' || config.report !== true)
  throw new Error('Only explicit read-only mode with report=true is supported')
id(config.run_id, 'run_id')
id(config.trace, 'trace')
text(config.mission, 'mission')
if (!/^MIS-[1-9][0-9]*$/.test(config.mission)) throw new Error('Invalid mission')
text(config.title, 'title')
object(config.roles, Object.keys(config.roles || {}), 'roles')
if (!Object.keys(config.roles).length) throw new Error('Roles are required')
for (const [name, role] of Object.entries(config.roles)) {
  id(name, 'role')
  object(role, ['model'], 'role')
  text(role.model, 'model')
  if (!/^[^\s/]+\/[^\s]+$/.test(role.model)) throw new Error('Use an explicit cell/model')
}
if (!Array.isArray(config.steps) || !config.steps.length || config.steps.length > 32)
  throw new Error('Supply 1 to 32 steps')
const steps = new Map()
for (const s of config.steps) {
  object(s, ['id', 'ticket', 'role', 'prompt', 'deps'], 'step')
  id(s.id, 'step id')
  if (steps.has(s.id)) throw new Error('Duplicate step id')
  id(s.role, 'step role')
  text(s.ticket, 'ticket')
  if (!/^END-[1-9][0-9]*$/.test(s.ticket)) throw new Error('Invalid ticket')
  if (!Object.hasOwn(config.roles, s.role)) throw new Error('Unknown role')
  text(s.prompt, 'prompt')
  if (s.prompt.length > 32000) throw new Error('Prompt exceeds 32000 characters')
  if (!Array.isArray(s.deps) || new Set(s.deps).size !== s.deps.length)
    throw new Error('Supply unique dependencies')
  s.deps.forEach((d) => id(d, 'dependency'))
  steps.set(s.id, s)
}
const order = []
const visiting = new Set()
const visited = new Set()
const visit = (key) => {
  if (visiting.has(key)) throw new Error('Dependency cycle')
  if (visited.has(key)) return
  const s = steps.get(key)
  if (!s) throw new Error('Unknown dependency')
  visiting.add(key)
  s.deps.slice().sort().forEach(visit)
  visiting.delete(key)
  visited.add(key)
  order.push(s)
}
Array.from(steps.keys()).sort().forEach(visit)
if (typeof endurance !== 'function') throw new Error('Host Endurance capability is required')
const identity = await endurance('agent_get_identity', {})
if (identity?.kind !== 'agent' || typeof identity.agentId !== 'string' || !identity.agentId.trim())
  throw new Error('Endurance CLI must authenticate as an agent')

const schema = {
  type: 'object', additionalProperties: false,
  properties: {
    success: { type: 'boolean' }, summary: { type: 'string', minLength: 1 },
    evidence: { type: 'array', minItems: 1, items: { type: 'string', minLength: 1 } },
    findings: { type: 'array', items: {
      type: 'object', additionalProperties: false,
      properties: { text: { type: 'string', minLength: 1 }, cite: { type: 'string', minLength: 1 } },
      required: ['text', 'cite'],
    } },
  },
  required: ['success', 'summary', 'evidence', 'findings'],
}
const root = `${config.run_id}:root`
const report = (kind, span, payload, ticket) => endurance('squad_report', {
  kind, trace_id: config.trace, span_id: span,
  ...(ticket ? { ticket, parent_span_id: root } : { mission: config.mission }),
  payload, idempotency_key: `${config.trace}:${span}:${kind}`,
})
await report('started', root, { title: config.title, plan: {
  mode: config.mode, steps: order.map(({ id, ticket, role, deps }) => ({ id, ticket, role, deps })),
} })
const results = new Map()
phase('Review')
try {
  for (const s of order) {
    if (s.deps.some((d) => results.get(d).status !== 'done')) {
      results.set(s.id, { id: s.id, status: 'blocked', reason: 'Dependency failed; not launched' })
      continue
    }
    const prompt = `Review the supplied task without changing files. Return a structured result with success, summary, evidence and findings. Cite observed evidence; do not invent it.\n\n${s.prompt}`
    const snapshot = await endurance('prompt_snapshot_put', { text: prompt })
    if (!/^sha256:[0-9a-f]{64}$/.test(snapshot?.hash)) throw new Error('Invalid prompt snapshot hash')
    const span = `${config.run_id}:step:${s.id}`
    const payload = {
      role: s.role, agent: identity.agentId, model: config.roles[s.role].model,
      profile: snapshot.hash, harness: 'plasma',
    }
    await report('step_started', span, payload, s.ticket)
    let result
    try {
      result = await agent(prompt, {
        label: s.id, model: config.roles[s.role].model, subagent_type: 'sf-reviewer', schema,
      })
      object(result, ['success', 'summary', 'findings', 'evidence'], 'worker result')
      if (typeof result.success !== 'boolean') throw new Error('Invalid success')
      text(result.summary, 'summary')
      if (!Array.isArray(result.evidence) || !result.evidence.length || !Array.isArray(result.findings))
        throw new Error('Evidence and findings required')
      result.evidence.forEach((e) => text(e, 'evidence'))
      for (const f of result.findings) {
        object(f, ['text', 'cite'], 'finding')
        text(f.text, 'finding text')
        text(f.cite, 'finding cite')
      }
    } catch (_) {
      result = { success: false, summary: 'Worker failed; inspect the host journal', findings: [], evidence: [] }
    }
    await report('step_finished', span, {
      ...payload, outcome: result.success ? 'done' : 'failed',
      summary: `${result.summary}\nEvidence: ${result.evidence.join('; ')}`, findings: result.findings,
    }, s.ticket)
    results.set(s.id, { id: s.id, status: result.success ? 'done' : 'failed', ...result })
  }
} catch (error) {
  await report('finished', root, { outcome: 'failed', summary: 'Squad interrupted; inspect the host journal' })
  throw error
}
const outcome = Array.from(results.values())
await report('finished', root, {
  outcome: outcome.every((r) => r.status === 'done') ? 'done' : 'failed',
  summary: outcome.map((r) => `${r.id}: ${r.status}`).join(', '),
})
return { run_id: config.run_id, trace: config.trace, outcome }
