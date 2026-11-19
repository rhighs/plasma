(() => {
  "use strict"
  const host = globalThis.__host
  const args = JSON.parse(globalThis.__args)
  delete globalThis.__host
  delete globalThis.__args
  const DATE =
    "Date.now() / new Date() are unavailable in workflow scripts (breaks resume). Stamp results after the workflow returns, or pass timestamps via args."
  const RANDOM =
    "Math.random() is unavailable in workflow scripts (breaks resume). For N independent samples, include the index in the agent label or prompt."
  const pending = new Map()
  let seq = 0
  let current
  let spent = host.spent
  const define = (name, value) =>
    Object.defineProperty(globalThis, name, { value, writable: false, configurable: false })
  const format = (v) => {
    if (typeof v === "string") return v
    if (v === undefined || typeof v === "function" || typeof v === "symbol") return String(v)
    try {
      return JSON.stringify(v) ?? String(v)
    } catch {
      return String(v)
    }
  }
  const message = (e) => (e && typeof e === "object" && "message" in e ? String(e.message) : String(e))
  const failure = (e) => {
    if (!e || typeof e !== "object") return String(e)
    const head = `${e.name || "Error"}: ${message(e)}`
    return typeof e.stack === "string" && e.stack ? `${head}\n${e.stack}` : head
  }
  const collapse = (s) => s.replace(/\s+/g, " ").trim()
  const label = (v, prompt) => (typeof v === "string" && collapse(v)) || collapse(prompt).slice(0, 60)
  const schema = (s) => {
    const object = (v) => v !== null && typeof v === "object" && !Array.isArray(v)
    if (!object(s))
      throw new Error("agent({schema}) received an invalid JSON Schema: the schema must be an object")
    if (s.type !== "object" || !object(s.properties))
      throw new Error(
        "agent({schema}) received an unusable JSON Schema — the root must be {type: 'object', properties: {...}}. The subagent was not started — fix the schema and call agent() again.",
      )
    const required = Array.isArray(s.required) ? s.required : []
    const missing = required.filter((k) => typeof k !== "string" || !Object.hasOwn(s.properties, k))
    const forbidden = required.filter((k) => s.properties[k] === false)
    if (forbidden.length)
      throw new Error(`agent({schema}) forbids required properties: ${forbidden.join(", ")}. The subagent was not started.`)
    if (missing.length)
      throw new Error(
        `agent({schema}) received an unusable JSON Schema — required keys missing from properties: ${missing.join(", ")}. The subagent was not started — fix the schema and call agent() again.`,
      )
  }
  const settled = (kind, results) =>
    results.map((r, i) => {
      if (r.status === "fulfilled") return r.value
      host.log(`${kind}[${i}] failed: ${message(r.reason)}`)
      return null
    })

  const RealDate = Date
  function SafeDate(...values) {
    if (!new.target || values.length === 0) throw new Error(DATE)
    return Reflect.construct(RealDate, values, new.target)
  }
  SafeDate.prototype = RealDate.prototype
  SafeDate.parse = RealDate.parse
  SafeDate.UTC = RealDate.UTC
  SafeDate.now = () => {
    throw new Error(DATE)
  }
  globalThis.Date = SafeDate
  Math.random = () => {
    throw new Error(RANDOM)
  }

  define("__settle", (id, ok, payload, total) => {
    spent = total
    const p = pending.get(id)
    if (!p) return
    pending.delete(id)
    if (ok) p.resolve(JSON.parse(payload))
    else p.reject(new Error(payload))
  })
  define("__start", (fn) => {
    fn().then(
      (v) => {
        try {
          host.done(true, JSON.stringify(v === undefined ? null : v) ?? "null")
        } catch (e) {
          host.done(false, `workflow result is not JSON: ${message(e)}`)
        }
      },
      (e) => host.done(false, failure(e)),
    )
  })
  define("agent", function agent(prompt, opts) {
    return new Promise((resolve, reject) => {
      if (typeof prompt !== "string") throw new TypeError("agent(prompt, opts) expects the prompt as a string")
      if (opts !== undefined && (opts === null || typeof opts !== "object" || Array.isArray(opts)))
        throw new TypeError("agent(prompt, opts) expects opts to be an object")
      const o = opts ?? {}
      if (o.schema !== undefined) schema(o.schema)
      const id = ++seq
      pending.set(id, { resolve, reject })
      host.call(
        id,
        prompt,
        JSON.stringify({
          ...o,
          label: label(o.label, prompt),
          phase: typeof o.phase === "string" ? o.phase : current,
        }),
      )
    })
  })
  define("endurance", function endurance(operation, args) {
    return new Promise((resolve, reject) => {
      if (typeof operation !== "string") throw new TypeError("endurance() expects an operation string")
      if (args === null || typeof args !== "object" || Array.isArray(args))
        throw new TypeError("endurance() expects an args object")
      const payload = JSON.stringify(args)
      if (!payload || !payload.startsWith("{")) throw new TypeError("endurance() expects a JSON object")
      const id = ++seq
      pending.set(id, { resolve, reject })
      host.endurance(id, operation, payload)
    })
  })
  define("parallel", async function parallel(thunks) {
    if (!Array.isArray(thunks)) throw new TypeError("parallel() expects an array of functions")
    if (thunks.length > 4096) throw new RangeError("parallel() accepts at most 4096 items")
    if (thunks.some((t) => typeof t !== "function"))
      throw new TypeError("parallel() expects an array of functions, not promises. Wrap each call: () => agent(...)")
    return settled("parallel", await Promise.allSettled(thunks.map((t) => (async () => t())())))
  })
  define("pipeline", async function pipeline(items, ...stages) {
    if (!Array.isArray(items)) throw new TypeError("pipeline() expects an array as the first argument")
    if (items.length > 4096) throw new RangeError("pipeline() accepts at most 4096 items")
    if (stages.some((s) => typeof s !== "function"))
      throw new TypeError("pipeline() stages must be functions: pipeline(items, item => ..., result => ...)")
    const run = async (item, index) => {
      let value = item
      for (const stage of stages) {
        value = await stage(value, item, index)
        if (value === null) return null
      }
      return value
    }
    return settled("pipeline", await Promise.allSettled(items.map(run)))
  })
  define("phase", function phase(title) {
    current = typeof title === "string" ? title : `[${typeof title}]`
    host.phase(current)
  })
  define("log", function log(value) {
    host.log(format(value))
  })
  const text = (tag) => (...values) => host.log(`${tag}${values.map(format).join(" ")}`)
  define(
    "console",
    Object.freeze({ log: text(""), info: text(""), debug: text(""), error: text("[error] "), warn: text("[warn] ") }),
  )
  define(
    "budget",
    Object.freeze({ total: null, spent: () => spent, remaining: () => Infinity }),
  )
  define("args", args)
})()
