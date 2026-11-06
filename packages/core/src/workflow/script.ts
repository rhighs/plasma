export * as WorkflowScript from "./script.js"

import { AsyncLocalStorage } from "node:async_hooks"
import { createHash } from "node:crypto"
import vm from "node:vm"

export const MAX_BYTES = 524288
export const MAX_ITEMS = 4096
export const MAX_AGENTS = 1000

export interface Phase {
  readonly title: string
  readonly detail?: string
  readonly model?: string
}

export interface Meta {
  readonly name: string
  readonly description: string
  readonly title?: string
  readonly whenToUse?: string
  readonly phases?: readonly Phase[]
}

export interface Parsed {
  readonly meta: Meta
  readonly body: string
}

export interface AgentOptions {
  readonly label?: unknown
  readonly phase?: unknown
  readonly schema?: unknown
  readonly model?: unknown
  readonly effort?: unknown
  readonly isolation?: unknown
  readonly agentType?: unknown
  readonly stallMs?: unknown
  readonly disallowedTools?: unknown
  readonly bashCommandClamp?: unknown
}

export interface AgentCall {
  /** The resume-journal key: the lane's previous key chained with the prompt and the cache-relevant options. */
  readonly key: string
  readonly index: number
  readonly label: string
  readonly phase?: string
  readonly prompt: string
  readonly opts: AgentOptions
}

export interface Host {
  readonly signal: AbortSignal
  readonly args: unknown
  readonly budget: number | null
  readonly cap: number
  readonly spent: () => number
  readonly agent: (call: AgentCall) => Promise<unknown>
  readonly phase: (title: string) => void
  readonly log: (message: string) => void
  /** A failure line; it is also logged. */
  readonly failure: (line: string) => void
  readonly child: (
    ref: string | { readonly scriptPath: string },
  ) => Promise<{ readonly name: string; readonly parsed: Parsed }>
  /** Milliseconds the script's synchronous slice may run before it is stopped. */
  readonly timeout?: number
}

export class ScriptError extends Error {
  override readonly name = "WorkflowScriptError"
}

const FIRST = "`export const meta = { name, description, phases }` must be the FIRST statement in the script"
const DATE =
  "Date.now() / new Date() are unavailable in workflow scripts (breaks resume). Stamp results after the workflow returns, or pass timestamps via args."
const RANDOM =
  "Math.random() is unavailable in workflow scripts (breaks resume). For N independent samples, include the index in the agent label or prompt."
const PLAIN_JS =
  "Workflow scripts must be plain JavaScript — common causes are TypeScript syntax (type annotations, interfaces, generics) and broken string quoting or escaping."
const NESTED =
  "workflow() cannot be called from within a child workflow — nesting is limited to one level. Inline the inner script or call its agents directly."
const RESERVED = new Set(["__proto__", "constructor", "prototype"])
const CACHE_KEYS = [
  "schema",
  "model",
  "effort",
  "isolation",
  "agentType",
  "disallowedTools",
  "bashCommandClamp",
] as const

/**
 * A source is a script (not a module) unless it is a `.ts`/`.mjs` file, a file that does not open with `meta`, uses
 * the `workflow(name, fn)` define form, or has a real top-level default export.
 */
export function isScript(source: string, file?: string) {
  if (file && /\.(ts|mts|mjs)$/.test(file)) return false
  const text = source.replace(/\r\n/g, "\n")
  if (file && !/^export\s+const\s+meta\s*=\s*\{/.test(text.slice(trivia(text, 0)))) return false
  if (DEFINE.test(text)) return false
  const transpiler = new Bun.Transpiler({ loader: "js" })
  try {
    return !transpiler.scan(text).exports.includes("default")
  } catch {}
  // Not a valid module: a script's top-level `return` lands here, so check the body as a script before falling
  // back to a default-export line, which keeps a broken module's own syntax error.
  try {
    transpiler.scan(`async function _check() {\n${parse(text).body}\n}`)
    return true
  } catch {
    return !/^\s*export\s+default\b/m.test(text)
  }
}

const DEFINE =
  /^\s*(export\s+(const|let|var)\s+[A-Za-z_$][\w$]*\s*=\s*)?workflow\s*\(\s*(["'`])[^"'`]*\3\s*,\s*(async\b|function\b|\(|[A-Za-z_$][\w$]*\s*=>)/m

export function parse(source: string): Parsed {
  const text = source.replace(/\r\n/g, "\n")
  if (Buffer.byteLength(text) > MAX_BYTES) throw new ScriptError(`Script exceeds ${MAX_BYTES} bytes`)
  const start = trivia(text, 0)
  const head = /^export\s+const\s+meta\s*=\s*/.exec(text.slice(start))
  if (!head || text[start + head[0].length] !== "{") throw new ScriptError(FIRST)
  const reader = { text, at: start + head[0].length }
  const meta = literal(reader)
  end(reader)
  return { meta: normalise(meta), body: text.slice(reader.at).replace(/^[\s;]+/, "") }
}

/** Rejects a body that does not compile, with the CC parse-error excerpt. */
export function check(body: string) {
  const wrapped = `async function _check() {'use strict';\n${body}\n}`
  const transpiler = new Bun.Transpiler({ loader: "js" })
  try {
    transpiler.transformSync(wrapped)
  } catch (cause) {
    throw new ScriptError(parseError(cause))
  }
  if (transpiler.scan(wrapped).imports.some((item) => item.kind === "dynamic-import"))
    throw new ScriptError("import() is not available in workflow scripts.")
  try {
    new vm.Script(`(async () => {'use strict';\n${body}\n})()`, { filename: "workflow.js" })
  } catch (cause) {
    throw new ScriptError(`SyntaxError: ${described(cause)}`)
  }
}

/** A FIFO counting semaphore. */
export function gate(size: number) {
  let free = size
  const waiting: Array<() => void> = []
  return {
    acquire: () =>
      free > 0 ? ((free -= 1), Promise.resolve()) : new Promise<void>((resolve) => void waiting.push(resolve)),
    release: () => {
      const next = waiting.shift()
      if (next) return next()
      free += 1
    },
  }
}

export const label = (value: unknown, prompt: string) =>
  (typeof value === "string" ? collapse(value) : "") || collapse(prompt).slice(0, 60)

/** Runs a parsed script against the host and resolves with its JSON-safe return value. */
export function run(parsed: Parsed, host: Host): Promise<unknown> {
  const state = {
    count: 0,
    index: 0,
    phase: undefined as string | undefined,
    groups: new Map<string, number>(),
    announced: new Set<string>(),
  }
  const lanes = new AsyncLocalStorage<{ key: string }>()
  const root = { key: "" }
  const lane = () => lanes.getStore() ?? root
  const timers = new Map<number, ReturnType<typeof setTimeout>>()
  let timerID = 0
  const never = new Promise<never>(() => {})

  const realm = (scope: { readonly group?: string; readonly prefix: string; readonly args: unknown }) => {
    const context = vm.createContext({}, { codeGeneration: { strings: false, wasm: false } })
    vm.runInContext(shim, context)
    const json = vm.runInContext("JSON", context) as JSON
    const into = (value: unknown) => (value === undefined ? undefined : json.parse(JSON.stringify(value) ?? "null"))
    const log = (message: string) => host.log(`${scope.prefix}${message}`)

    const agent = (prompt: unknown, opts?: unknown): Promise<unknown> => {
      if (host.signal.aborted) return never
      try {
        if (typeof prompt !== "string") throw new TypeError("agent(prompt, opts) expects the prompt as a string")
        if (opts !== undefined && (opts === null || typeof opts !== "object" || Array.isArray(opts)))
          throw new TypeError("agent(prompt, opts) expects opts to be an object")
        const options = (opts ?? {}) as AgentOptions
        admit()
        if (options.isolation === "remote")
          throw new Error("agent({isolation:'remote'}) is not available in this build")
        if (options.schema !== undefined) schema(options.schema)
        state.count += 1
        state.index += 1
        const current = lane()
        current.key = `v2:${sha(current.key, prompt, canonical(options))}`
        const group = scope.group ?? (typeof options.phase === "string" ? options.phase : state.phase)
        return host
          .agent({
            key: current.key,
            index: state.index,
            label: label(options.label, prompt),
            ...(group !== undefined ? { phase: group } : {}),
            prompt,
            opts: options,
          })
          .then(into)
      } catch (cause) {
        return Promise.reject(cause)
      }
    }

    const fork = async <T>(kind: string, count: number, each: (index: number) => Promise<T>) => {
      const current = lane()
      const base = current.key
      const slots = Array.from({ length: count }, (_, index) => ({ key: sha(base, kind, `slot:${index}`) }))
      const results = await Promise.allSettled(slots.map((slot, index) => lanes.run(slot, () => each(index))))
      current.key = sha(base, ...slots.map((slot) => slot.key))
      return results
    }

    const parallel = async (thunks: unknown): Promise<unknown[]> => {
      if (!Array.isArray(thunks)) throw new TypeError("parallel() expects an array of functions")
      if (thunks.some((thunk) => typeof thunk !== "function"))
        throw new TypeError("parallel() expects an array of functions, not promises. Wrap each call: () => agent(...)")
      items("parallel", thunks.length)
      if (thunks.length === 0) return []
      admit()
      const results = await fork("parallel", thunks.length, async (index) => thunks[index]())
      return results.map((result, index) => {
        if (result.status === "fulfilled") return result.value
        host.failure(`parallel[${index}] failed: ${described(result.reason)}`)
        return null
      })
    }

    const pipeline = async (list: unknown, stages: unknown[]): Promise<unknown[]> => {
      if (!Array.isArray(list)) throw new TypeError("pipeline() expects an array as the first argument")
      if (stages.some((stage) => typeof stage !== "function"))
        throw new TypeError("pipeline() stages must be functions: pipeline(items, item => ..., result => ...)")
      items("pipeline", list.length)
      const results = await fork("pipeline", list.length, async (index) => {
        const item: unknown = list[index]
        let value = item
        for (const stage of stages as Array<(value: unknown, item: unknown, index: number) => unknown>) {
          value = await stage(value, item, index)
          if (value === null) return null
        }
        return value
      })
      return results.map((result, index) => {
        if (result.status === "fulfilled") return result.value
        host.failure(`pipeline[${index}] failed: ${described(result.reason)}`)
        return null
      })
    }

    const workflow = async (ref: unknown, args?: unknown): Promise<unknown> => {
      if (scope.group !== undefined) throw new Error(NESTED)
      if (
        typeof ref !== "string" &&
        !(ref && typeof ref === "object" && typeof (ref as { scriptPath?: unknown }).scriptPath === "string")
      )
        throw new TypeError("workflow() expects a workflow name (string) or {scriptPath: string}")
      const child = await host.child(
        typeof ref === "string" ? ref : { scriptPath: (ref as { scriptPath: string }).scriptPath },
      )
      const seen = (state.groups.get(child.name) ?? 0) + 1
      state.groups.set(child.name, seen)
      const group = `▸ ${child.name}${seen > 1 ? ` #${seen}` : ""}`
      announce(group)
      host.log(`▸ running dynamic workflow ${child.name}`)
      return execute(child.parsed.body, { group, prefix: `[${child.name}] `, args }).then(
        (value) => {
          host.log(`▸ ${child.name} done`)
          return into(value)
        },
        (cause: unknown) => {
          host.log(`▸ ${child.name} failed: ${described(cause)}`)
          throw cause
        },
      )
    }

    // Everything the script can reach is created inside its own realm: host functions, promises and errors never
    // cross, so `agent.constructor` or an awaited value cannot lead back to the host's Function or process.
    const envelope = (pending: Promise<unknown>) =>
      pending.then(
        (value) => ({ ok: true, value }),
        (cause: unknown) => ({ ok: false, ...fault(cause) }),
      )
    const sync = (fn: () => unknown) => {
      try {
        return { ok: true, value: fn() }
      } catch (cause) {
        return { ok: false, ...fault(cause) }
      }
    }
    const install = vm.runInContext(bootstrap, context) as (bridge: unknown) => void
    install({
      agent: (prompt: unknown, opts: unknown) => envelope(agent(prompt, opts)),
      parallel: (thunks: unknown) => envelope(Promise.resolve().then(() => parallel(thunks))),
      pipeline: (list: unknown, stages: unknown[]) => envelope(Promise.resolve().then(() => pipeline(list, stages))),
      workflow: (ref: unknown, args: unknown) => envelope(Promise.resolve().then(() => workflow(ref, args))),
      phase: (title: unknown) =>
        sync(() => {
          if (scope.group !== undefined) return
          const value = typeof title === "string" ? title : `[${typeof title}]`
          state.phase = value
          announce(value)
        }),
      log: (values: unknown[], tag: string) => sync(() => log(`${tag}${values.map(format).join(" ")}`)),
      spent: () => host.spent(),
      total: host.budget,
      args: into(scope.args),
      setTimeout: (fn: () => void, ms: unknown) =>
        sync(() => {
          const id = ++timerID
          timers.set(
            id,
            setTimeout(
              () => {
                timers.delete(id)
                fn()
              },
              typeof ms === "number" ? ms : 0,
            ),
          )
          return id
        }),
      clearTimeout: (id: unknown) =>
        sync(() => {
          if (typeof id !== "number") return
          clearTimeout(timers.get(id))
          timers.delete(id)
        }),
    })
    return context
  }

  function announce(title: string) {
    if (state.announced.has(title)) return
    state.announced.add(title)
    host.phase(title)
  }

  function admit() {
    if (state.count >= host.cap)
      throw new Error(
        `Workflow agent() call cap reached (${host.cap}). This usually means a loop using budget.remaining() never terminates because no token budget was set — remaining() returns Infinity when budget.total is null. Add a hard iteration cap to the loop, or pass a token budget.`,
      )
    if (host.budget !== null && host.budget > 0 && host.spent() >= host.budget)
      throw new Error(
        `Workflow token budget exceeded (${host.spent()} / ${host.budget} output tokens). Stopping further agent() calls. In-flight agents will complete; their results are preserved.`,
      )
  }

  function execute(body: string, scope: { readonly group?: string; readonly prefix: string; readonly args: unknown }) {
    const context = realm(scope)
    const script = (() => {
      try {
        return new vm.Script(`(async () => {'use strict';\n${body}\n})()`, { filename: "workflow.js" })
      } catch (cause) {
        throw new ScriptError(
          `${scope.group ? `workflow('${scope.prefix.slice(1, -2)}'): ` : ""}SyntaxError: ${described(cause)}`,
        )
      }
    })()
    return Promise.resolve(script.runInContext(context, { timeout: host.timeout ?? SYNC_TIMEOUT }) as Promise<unknown>)
  }

  const clear = () => {
    for (const timer of timers.values()) clearTimeout(timer)
    timers.clear()
  }
  const aborted = new Promise<never>((_, reject) => {
    const stop = () => {
      clear()
      reject(new ScriptError("Workflow aborted"))
    }
    if (host.signal.aborted) return stop()
    host.signal.addEventListener("abort", stop, { once: true })
  })
  aborted.catch(() => {})
  return Promise.race([
    Promise.resolve().then(() => execute(parsed.body, { prefix: "", args: host.args })),
    aborted,
  ]).then(result)
}

const SYNC_TIMEOUT = 30_000

function fault(cause: unknown) {
  return {
    name:
      cause instanceof ScriptError
        ? "WorkflowScriptError"
        : cause && typeof cause === "object" && "name" in cause && typeof cause.name === "string"
          ? cause.name
          : "Error",
    message: described(cause),
  }
}

const bootstrap = `(bridge) => {
  "use strict"
  const kinds = { TypeError, RangeError, SyntaxError }
  const unwrap = (outcome) => {
    if (outcome.ok) return outcome.value
    const error = new (kinds[outcome.name] ?? Error)(outcome.message)
    if (!(outcome.name in kinds) && outcome.name !== "Error") Object.defineProperty(error, "name", { value: outcome.name })
    throw error
  }
  const handled = (promise) => {
    promise.catch(() => {})
    return promise
  }
  const call = (fn) => handled((async () => unwrap(await fn()))())
  const text = (values, tag) => unwrap(bridge.log(Array.from(values), tag))
  const define = (name, value) => Object.defineProperty(globalThis, name, { value, writable: false, configurable: false })
  define("agent", function agent(prompt, opts) { return call(() => bridge.agent(prompt, opts)) })
  define("parallel", function parallel(thunks) { return call(async () => { const outcome = await bridge.parallel(thunks); return outcome.ok ? { ok: true, value: Array.from(outcome.value) } : outcome }) })
  define("pipeline", function pipeline(items, ...stages) { return call(async () => { const outcome = await bridge.pipeline(items, stages); return outcome.ok ? { ok: true, value: Array.from(outcome.value) } : outcome }) })
  define("workflow", function workflow(ref, args) { return call(() => bridge.workflow(ref, args)) })
  define("phase", function phase(title) { unwrap(bridge.phase(title)) })
  define("log", function log(message) { text([message], "") })
  define("console", Object.freeze({
    log: (...values) => text(values, ""),
    info: (...values) => text(values, ""),
    debug: (...values) => text(values, ""),
    error: (...values) => text(values, "[error] "),
    warn: (...values) => text(values, "[warn] "),
  }))
  const total = bridge.total
  define("budget", Object.freeze({
    total,
    spent: () => bridge.spent(),
    remaining: () => (total === null ? Infinity : Math.max(0, total - bridge.spent())),
  }))
  define("args", bridge.args)
  define("setTimeout", function setTimeout(fn, ms, ...rest) {
    if (typeof fn !== "function") throw new TypeError("setTimeout() expects a function")
    return unwrap(bridge.setTimeout(() => { try { fn(...rest) } catch (error) { text([String(error && error.message || error)], "[error] ") } }, ms))
  })
  define("clearTimeout", function clearTimeout(id) { unwrap(bridge.clearTimeout(id)) })
}`

/** The message of anything a script throws, including errors from the script's own realm. */
export function described(cause: unknown) {
  if (cause && typeof cause === "object" && "message" in cause) return String(cause.message)
  return String(cause)
}

/** `Name: message`, the form a failed run records. */
export function failure(cause: unknown) {
  if (cause instanceof ScriptError) return cause.message
  if (cause && typeof cause === "object" && "name" in cause && cause.name === "WorkflowScriptError")
    return described(cause)
  if (cause && typeof cause === "object" && "message" in cause)
    return `${"name" in cause && typeof cause.name === "string" ? cause.name : "Error"}: ${String(cause.message)}`
  return String(cause)
}

function result(value: unknown) {
  if (typeof value === "function") throw new Error("workflow result cannot be a function")
  if (value === undefined) return null
  const plain = (() => {
    try {
      return JSON.stringify(value)
    } catch {
      return undefined
    }
  })()
  const cloned: unknown = JSON.parse(plain ?? JSON.stringify(value, acyclic()) ?? "null")
  return cloned
}

// Drops only true cycles: an object is skipped when it is already an ancestor on the current path.
function acyclic() {
  const path: unknown[] = []
  return function (this: unknown, _key: string, item: unknown) {
    if (typeof item === "function") return undefined
    if (!item || typeof item !== "object") return item
    while (path.length && path.at(-1) !== this) path.pop()
    if (path.includes(item)) return undefined
    path.push(item)
    return item
  }
}

function items(kind: string, count: number) {
  if (count > MAX_ITEMS)
    throw new RangeError(`${kind}() received ${count} items; at most ${MAX_ITEMS} are allowed per call.`)
}

function schema(value: unknown) {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Error("agent({schema}) received an invalid JSON Schema: the schema must be an object")
  const rules = value as { type?: unknown; properties?: unknown; required?: unknown }
  if (rules.type !== "object" || !rules.properties || typeof rules.properties !== "object")
    throw new Error(
      "agent({schema}) received an unusable JSON Schema — the root must be {type: 'object', properties: {...}}. The subagent was not started — fix the schema and call agent() again.",
    )
  const missing = Array.isArray(rules.required)
    ? rules.required.filter((key) => typeof key !== "string" || !(key in (rules.properties as object)))
    : []
  if (missing.length)
    throw new Error(
      `agent({schema}) received an unusable JSON Schema — required keys missing from properties: ${missing.join(", ")}. The subagent was not started — fix the schema and call agent() again.`,
    )
}

const collapse = (value: string) => value.replace(/\s+/g, " ").trim()

const sha = (...parts: string[]) => createHash("sha256").update(parts.join("\0")).digest("hex")

function canonical(options: AgentOptions) {
  const sorted = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(sorted)
    if (!value || typeof value !== "object") return value
    return Object.fromEntries(
      Object.keys(value)
        .toSorted()
        .flatMap((key) => {
          const item = (value as Record<string, unknown>)[key]
          return item === undefined || typeof item === "function" ? [] : [[key, sorted(item)]]
        }),
    )
  }
  return JSON.stringify(
    sorted(Object.fromEntries(CACHE_KEYS.flatMap((key) => (options[key] === undefined ? [] : [[key, options[key]]])))),
  )
}

function format(value: unknown) {
  if (typeof value === "string") return value
  if (value === undefined || typeof value === "function" || typeof value === "symbol") return String(value)
  try {
    return JSON.stringify(value) ?? String(value)
  } catch {
    return String(value)
  }
}

const shim = `(() => {
  "use strict"
  const RealDate = Date
  const SafeDate = function Date(...values) {
    if (!new.target || values.length === 0) throw new Error(${JSON.stringify(DATE)})
    return Reflect.construct(RealDate, values, new.target)
  }
  SafeDate.prototype = RealDate.prototype
  SafeDate.parse = RealDate.parse
  SafeDate.UTC = RealDate.UTC
  SafeDate.now = () => { throw new Error(${JSON.stringify(DATE)}) }
  Object.defineProperty(RealDate.prototype, "constructor", { value: SafeDate })
  Object.freeze(SafeDate)
  Object.defineProperty(globalThis, "Date", { value: SafeDate })
  Object.defineProperty(Math, "random", { value: () => { throw new Error(${JSON.stringify(RANDOM)}) } })
})()`

function parseError(cause: unknown) {
  const first = (
    cause && typeof cause === "object" && "errors" in cause && Array.isArray(cause.errors) && cause.errors.length
      ? cause.errors[0]
      : cause
  ) as { message?: string; position?: { lineText?: string; column?: number } | null }
  const message = first?.message ?? described(cause)
  const position = first?.position
  if (!position?.lineText) return `Script parse error: ${message}\n\n${PLAIN_JS}`
  const column = position.column ?? 0
  const offset = position.lineText.length <= 80 ? 0 : Math.max(0, Math.min(column - 40, position.lineText.length - 80))
  return `Script parse error: ${message}\n\n${position.lineText.slice(offset, offset + 80)}\n${" ".repeat(Math.max(0, column - offset))}^\n\n${PLAIN_JS}`
}

const pure = (reason: string) => new ScriptError(`meta must be a pure literal: ${reason}`)

interface Reader {
  readonly text: string
  at: number
}

function trivia(text: string, from: number) {
  let at = from
  while (at < text.length) {
    if (/\s/.test(text[at]!)) at += 1
    else if (text.startsWith("//", at)) at = text.indexOf("\n", at) < 0 ? text.length : text.indexOf("\n", at)
    else if (text.startsWith("/*", at)) at = text.indexOf("*/", at) < 0 ? text.length : text.indexOf("*/", at) + 2
    else break
  }
  return at
}

function end(reader: Reader) {
  while (reader.at < reader.text.length) {
    const char = reader.text[reader.at]!
    if (char === " " || char === "\t") reader.at += 1
    else if (reader.text.startsWith("/*", reader.at)) {
      const close = reader.text.indexOf("*/", reader.at)
      reader.at = close < 0 ? reader.text.length : close + 2
    } else break
  }
  const char = reader.text[reader.at]
  if (char === undefined || char === "\n" || reader.text.startsWith("//", reader.at)) return
  if (char === ";") {
    reader.at += 1
    return
  }
  if (char === ",") throw new ScriptError(FIRST)
  throw pure(`non-literal node type in meta: ${trailing(reader)}`)
}

function trailing(reader: Reader) {
  const rest = reader.text.slice(reader.at)
  if (rest.startsWith("?.") || rest.startsWith(".") || rest.startsWith("[")) return "MemberExpression"
  if (rest.startsWith("(")) return "CallExpression"
  if (rest.startsWith("`")) return "TaggedTemplateExpression"
  if (rest.startsWith("&&") || rest.startsWith("||") || rest.startsWith("??")) return "LogicalExpression"
  if (rest.startsWith("?")) return "ConditionalExpression"
  if (/^=(?!=)/.test(rest)) return "AssignmentExpression"
  if (/^[-+*/%<>=!&|^]/.test(rest) || /^(in|instanceof)\b/.test(rest)) return "BinaryExpression"
  return "SequenceExpression"
}

function literal(reader: Reader): unknown {
  reader.at = trivia(reader.text, reader.at)
  const { text } = reader
  const char = text[reader.at]
  if (char === "{") return object(reader)
  if (char === "[") return array(reader)
  if (char === '"' || char === "'") return string(reader, char)
  if (char === "`") return template(reader)
  if (text.startsWith("...", reader.at)) throw pure("spread not allowed in meta")
  if (char === "-") {
    reader.at = trivia(text, reader.at + 1)
    if (!/[\d.]/.test(text[reader.at] ?? "")) throw pure("only negative-number unary allowed in meta")
    return -number(reader)
  }
  if (char === "+" || char === "!" || char === "~") throw pure("only negative-number unary allowed in meta")
  if (/[\d.]/.test(char ?? "")) return number(reader)
  if (char === "(") {
    if (/^\([^)]*\)\s*=>/.test(text.slice(reader.at)))
      throw pure("non-literal node type in meta: ArrowFunctionExpression")
    reader.at += 1
    const value = literal(reader)
    reader.at = trivia(text, reader.at)
    if (text[reader.at] !== ")") throw pure(`non-literal node type in meta: ${trailing(reader)}`)
    reader.at += 1
    return value
  }
  const word = /^[A-Za-z_$][\w$]*/.exec(text.slice(reader.at))?.[0]
  if (!word) throw pure(`non-literal node type in meta: ${char === undefined ? "EOF" : "Unknown"}`)
  reader.at += word.length
  if (word === "true") return true
  if (word === "false") return false
  if (word === "null") return null
  const kinds: Record<string, string> = {
    new: "NewExpression",
    function: "FunctionExpression",
    class: "ClassExpression",
    async: "ArrowFunctionExpression",
    this: "ThisExpression",
    typeof: "UnaryExpression",
    void: "UnaryExpression",
    await: "AwaitExpression",
  }
  if (kinds[word]) throw pure(`non-literal node type in meta: ${kinds[word]}`)
  const after = trivia(text, reader.at)
  if (text.startsWith("=>", after)) throw pure("non-literal node type in meta: ArrowFunctionExpression")
  if (text[after] === "(") throw pure("non-literal node type in meta: CallExpression")
  if (text[after] === "." || text[after] === "[") throw pure("non-literal node type in meta: MemberExpression")
  if (text[after] === "`") throw pure("non-literal node type in meta: TaggedTemplateExpression")
  throw pure("non-literal node type in meta: Identifier")
}

function separator(reader: Reader, close: string) {
  reader.at = trivia(reader.text, reader.at)
  const char = reader.text[reader.at]
  if (char === ",") {
    reader.at += 1
    return false
  }
  if (char === close) return true
  if (char === undefined) throw new ScriptError(`Script parse error: Unexpected end of input in meta\n\n${PLAIN_JS}`)
  throw pure(`non-literal node type in meta: ${trailing(reader)}`)
}

function object(reader: Reader) {
  const { text } = reader
  const value: Record<string, unknown> = {}
  reader.at += 1
  while (true) {
    reader.at = trivia(text, reader.at)
    if (text[reader.at] === "}") {
      reader.at += 1
      return value
    }
    if (text.startsWith("...", reader.at)) throw pure("spread not allowed in meta")
    if (text[reader.at] === "[") throw pure("computed keys not allowed in meta")
    if (text[reader.at] === "*") throw pure("methods/accessors not allowed in meta")
    const key = name(reader)
    const after = trivia(text, reader.at)
    if (
      (key.word === "get" || key.word === "set" || key.word === "async") &&
      /^[A-Za-z_$'"[\d*]/.test(text[after] ?? "")
    )
      throw pure("methods/accessors not allowed in meta")
    if (text[after] === "(") throw pure("methods/accessors not allowed in meta")
    if (text[after] === "," || text[after] === "}") throw pure("only plain properties allowed in meta")
    if (text[after] === "=") throw pure("only plain properties allowed in meta")
    if (text[after] !== ":") throw pure(`non-literal node type in meta: ${trailing({ text, at: after })}`)
    if (RESERVED.has(key.value)) throw pure(`reserved key name not allowed in meta: ${key.value}`)
    reader.at = after + 1
    value[key.value] = literal(reader)
    if (separator(reader, "}")) {
      reader.at += 1
      return value
    }
  }
}

function name(reader: Reader): { value: string; word?: string } {
  const { text } = reader
  const char = text[reader.at]
  if (char === '"' || char === "'") return { value: string(reader, char) }
  if (char === "`") throw pure("unsupported key type in meta: TemplateLiteral")
  if (/[\d.]/.test(char ?? "")) return { value: String(number(reader)) }
  const word = /^[A-Za-z_$][\w$]*/.exec(text.slice(reader.at))?.[0]
  if (!word) throw pure(`unsupported key type in meta: ${char === "#" ? "PrivateIdentifier" : "Unknown"}`)
  reader.at += word.length
  return { value: word, word }
}

function array(reader: Reader) {
  const { text } = reader
  const value: unknown[] = []
  reader.at += 1
  while (true) {
    reader.at = trivia(text, reader.at)
    if (text[reader.at] === "]") {
      reader.at += 1
      return value
    }
    if (text[reader.at] === ",") throw pure("sparse arrays not allowed")
    value.push(literal(reader))
    if (separator(reader, "]")) {
      reader.at += 1
      return value
    }
  }
}

function number(reader: Reader) {
  const match = /^(0[xX][\da-fA-F_]+|0[oO][0-7_]+|0[bB][01_]+|(?:\d[\d_]*)?\.?\d[\d_]*(?:[eE][+-]?\d+)?)n?/.exec(
    reader.text.slice(reader.at),
  )
  if (!match) throw pure("non-literal node type in meta: Unknown")
  reader.at += match[0].length
  return Number(match[1]!.replace(/_/g, ""))
}

function string(reader: Reader, quote: string) {
  const { text } = reader
  let at = reader.at + 1
  let value = ""
  while (at < text.length && text[at] !== quote) {
    if (text[at] === "\n") break
    if (text[at] === "\\") {
      const [decoded, length] = escape(text, at)
      value += decoded
      at += length
      continue
    }
    value += text[at]
    at += 1
  }
  if (text[at] !== quote)
    throw new ScriptError(`Script parse error: Unterminated string constant in meta\n\n${PLAIN_JS}`)
  reader.at = at + 1
  return value
}

function template(reader: Reader) {
  const { text } = reader
  let at = reader.at + 1
  let value = ""
  while (at < text.length && text[at] !== "`") {
    if (text.startsWith("${", at)) throw pure("template interpolation not allowed in meta")
    if (text[at] === "\\") {
      const [decoded, length] = escape(text, at)
      value += decoded
      at += length
      continue
    }
    value += text[at]
    at += 1
  }
  if (text[at] !== "`") throw new ScriptError(`Script parse error: Unterminated template in meta\n\n${PLAIN_JS}`)
  reader.at = at + 1
  return value
}

function escape(text: string, at: number): [string, number] {
  const char = text[at + 1]
  const simple: Record<string, string> = { n: "\n", t: "\t", r: "\r", b: "\b", f: "\f", v: "\v", 0: "\0", "\n": "" }
  if (char !== undefined && char in simple) return [simple[char]!, 2]
  if (char === "x") return [String.fromCharCode(Number.parseInt(text.slice(at + 2, at + 4), 16)), 4]
  if (char === "u" && text[at + 2] === "{") {
    const close = text.indexOf("}", at)
    return [String.fromCodePoint(Number.parseInt(text.slice(at + 3, close), 16)), close - at + 1]
  }
  if (char === "u") return [String.fromCharCode(Number.parseInt(text.slice(at + 2, at + 6), 16)), 6]
  return [char ?? "", 2]
}

function normalise(value: unknown): Meta {
  const meta = value as Record<string, unknown>
  if (typeof meta.name !== "string" || !meta.name.trim()) throw new ScriptError("meta.name must be a non-empty string")
  if (typeof meta.description !== "string" || !meta.description.trim())
    throw new ScriptError("meta.description must be a non-empty string")
  const phases = Array.isArray(meta.phases)
    ? meta.phases.flatMap((item): Phase[] => {
        if (!item || typeof item !== "object" || typeof (item as { title?: unknown }).title !== "string") return []
        const phase = item as { title: string; detail?: unknown; model?: unknown }
        return [
          {
            title: phase.title,
            ...(typeof phase.detail === "string" ? { detail: phase.detail } : {}),
            ...(typeof phase.model === "string" ? { model: phase.model } : {}),
          },
        ]
      })
    : []
  return {
    name: meta.name,
    description: meta.description,
    ...(typeof meta.title === "string" ? { title: meta.title } : {}),
    ...(typeof meta.whenToUse === "string" ? { whenToUse: meta.whenToUse } : {}),
    ...(phases.length ? { phases } : {}),
  }
}
