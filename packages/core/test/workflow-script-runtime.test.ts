import { describe, expect, test } from "bun:test"
import { WorkflowScript } from "@plasma/core/workflow/script"

const host = (overrides: Partial<WorkflowScript.Host> = {}) => {
  const calls: WorkflowScript.AgentCall[] = []
  const logs: string[] = []
  const phases: string[] = []
  const value: WorkflowScript.Host = {
    signal: new AbortController().signal,
    args: undefined,
    budget: null,
    cap: 1000,
    spent: () => 0,
    agent: async (call) => {
      calls.push(call)
      if (call.prompt.startsWith("fail")) throw new Error(`no ${call.prompt}`)
      return call.prompt.startsWith("null") ? null : `r:${call.prompt}`
    },
    phase: (title) => void phases.push(title),
    log: (message) => void logs.push(message),
    failure: (line) => void logs.push(`failure: ${line}`),
    child: async (ref) => ({
      name: String(ref),
      parsed: WorkflowScript.parse(
        `export const meta = { name: "c", description: "d" }\nreturn await agent("child " + args)`,
      ),
    }),
    ...overrides,
  }
  return { host: value, calls, logs, phases }
}

const run = (body: string, overrides: Partial<WorkflowScript.Host> = {}) => {
  const fixture = host(overrides)
  return WorkflowScript.run(
    WorkflowScript.parse(`export const meta = { name: "t", description: "d" }\n${body}`),
    fixture.host,
  ).then((value) => ({ ...fixture, value }))
}

const meta = (literal: string) => {
  try {
    WorkflowScript.parse(`export const meta = ${literal}\nreturn 1`)
    return "ok"
  } catch (cause) {
    return (cause as Error).message
  }
}

describe("workflow script runtime", () => {
  test("parses meta as a pure literal with Claude Code's errors", () => {
    expect(
      WorkflowScript.parse(
        `// lead\nexport const meta = { name: 'n', description: "d", phases: [{ title: 'A', model: 'opus' }, 'B'] };\n\nphase('A')`,
      ),
    ).toEqual({
      meta: { name: "n", description: "d", phases: [{ title: "A", model: "opus" }] },
      body: "phase('A')",
    })
    expect(meta("{ name: x, description: 'd' }")).toBe(
      "meta must be a pure literal: non-literal node type in meta: Identifier",
    )
    expect(meta("{ name: 'n', description: `a${'$'}{b}` }")).toBe(
      "meta must be a pure literal: template interpolation not allowed in meta",
    )
    expect(meta("{ name: 'n', description: 'd', ...rest }")).toBe(
      "meta must be a pure literal: spread not allowed in meta",
    )
    expect(meta("{ name: 'n', description: 'd', p: [1,,2] }")).toBe(
      "meta must be a pure literal: sparse arrays not allowed",
    )
    expect(meta("{ name: 'n', description: 'd', [k]: 1 }")).toBe(
      "meta must be a pure literal: computed keys not allowed in meta",
    )
    expect(meta("{ name: 'n', description: 'd', go() {} }")).toBe(
      "meta must be a pure literal: methods/accessors not allowed in meta",
    )
    expect(meta("{ name: 'n', description: 'd', constructor: 1 }")).toBe(
      "meta must be a pure literal: reserved key name not allowed in meta: constructor",
    )
    expect(meta("{ name: 'n', description: 'd', n: !1 }")).toBe(
      "meta must be a pure literal: only negative-number unary allowed in meta",
    )
    expect(meta("{ name: 'n', description: 'd', n: -1 }")).toBe("ok")
    expect(meta("{ name: '', description: 'd' }")).toBe("meta.name must be a non-empty string")
    expect(meta("{ name: 'n' }")).toBe("meta.description must be a non-empty string")
    expect(() => WorkflowScript.parse("const a = 1\nexport const meta = { name: 'n', description: 'd' }")).toThrow(
      "`export const meta = { name, description, phases }` must be the FIRST statement in the script",
    )
  })

  test("reports body syntax errors with an excerpt and refuses dynamic import", () => {
    expect(() => WorkflowScript.check('const a = 1\nconst b: string = "x"')).toThrow(
      'Script parse error: Expected ";" but found ":"\n\nconst b: string = "x"\n        ^\n\nWorkflow scripts must be plain JavaScript',
    )
    expect(() => WorkflowScript.check('await import("fs")')).toThrow("import() is not available in workflow scripts.")
  })

  test("tells scripts from modules", () => {
    expect(WorkflowScript.isScript("export const meta = {}\nawait workflow('x')")).toBe(true)
    expect(WorkflowScript.isScript("export const meta = {}\nreturn await workflow('x', args)")).toBe(true)
    expect(WorkflowScript.isScript("export const meta = {}\nexport default async (ctx) => 1")).toBe(false)
    expect(WorkflowScript.isScript('workflow("x", async (ctx) => 1)')).toBe(false)
    expect(WorkflowScript.isScript('workflow("x", run)\nasync function run(ctx) {}', "/w/flow.js")).toBe(false)
    expect(WorkflowScript.isScript("export const meta = {}\nexport const w = workflow('x', async (ctx) => 1)")).toBe(
      false,
    )
    expect(WorkflowScript.isScript("module.exports = async (ctx) => 1", "/w/flow.js")).toBe(false)
    expect(WorkflowScript.isScript("const x = 1\nexport const meta = {}")).toBe(true)
    expect(WorkflowScript.isScript("export const meta = {}\nawait agent(`\nexport default 1`)")).toBe(true)
    expect(
      WorkflowScript.isScript(
        "export const meta = { name: 'n', description: 'd' }\nconst x = await agent(`\nexport default 1`)\nreturn x",
      ),
    ).toBe(true)
    expect(WorkflowScript.isScript("export default async () => {\n  const x = ;\n}")).toBe(false)
    expect(WorkflowScript.isScript("export const meta = {}\nawait agent('x')", "/w/flow.ts")).toBe(false)
    expect(WorkflowScript.isScript("export const meta = {}\nawait agent('x')", "/w/flow.mjs")).toBe(false)
    expect(WorkflowScript.isScript("export const meta = {}\nawait agent('x')", "/w/flow.js")).toBe(true)
  })

  test("keeps the host realm out of reach of the script", async () => {
    const { value } = await run(`
const blocked = (fn) => { try { fn(); return "reached" } catch (e) { return e.message.includes("Code generation") ? "blocked" : e.message } }
const fail = await agent("fail x").catch((e) => e)
const empty = await parallel([])
const results = [
  blocked(() => agent.constructor("return 1")),
  blocked(() => parallel.constructor("return 1")),
  blocked(() => agent("a").constructor.constructor("return 1")),
  blocked(() => empty.constructor.constructor("return 1")),
  blocked(() => (await_ => 0).constructor("return 1")),
  blocked(() => fail.constructor.constructor("return 1")),
  blocked(() => console.log.constructor("return 1")),
  blocked(() => budget.spent.constructor("return 1")),
]
const awaited = await agent("b")
const arr = await parallel([() => 1])
results.push(blocked(() => awaited.constructor.constructor("return 1")))
results.push(blocked(() => arr.constructor.constructor("return 1")))
return { results, failName: fail.name, failMessage: fail.message, process: typeof process, bun: typeof Bun, isArray: arr instanceof Array }`)
    expect(value).toEqual({
      results: Array.from({ length: 10 }, () => "blocked"),
      failName: "Error",
      failMessage: "no fail x",
      process: "undefined",
      bun: "undefined",
      isArray: true,
    })
  })

  test("returns shared references intact and drops only cycles", async () => {
    const { value } = await run(`
const a = { x: 1 }
const loop = { name: "loop" }
loop.self = loop
return { p: a, q: a, r: [a, a], loop }`)
    expect(value).toEqual({ p: { x: 1 }, q: { x: 1 }, r: [{ x: 1 }, { x: 1 }], loop: { name: "loop" } })
  })

  test("stops a synchronous loop at the timeout", async () => {
    await expect(run("while (true) {}", { timeout: 100 })).rejects.toThrow("timed out")
  })

  test("reads the phase when agent() is called and announces each phase once", async () => {
    const { calls, phases } = await run(`
phase("A")
const first = agent("a")
phase("B")
await first
for (let i = 0; i < 3; i++) { phase("Loop"); await agent("l" + i) }
phase("A")`)
    expect(calls.map((call) => [call.prompt, call.phase])).toEqual([
      ["a", "A"],
      ["l0", "Loop"],
      ["l1", "Loop"],
      ["l2", "Loop"],
    ])
    expect(phases).toEqual(["A", "B", "Loop"])
  })

  test("keys agents after an await inside a parallel slot by that slot's lane", async () => {
    const keys = (delays: Record<string, number>) => {
      const seen: WorkflowScript.AgentCall[] = []
      return run(
        `return await parallel([async () => { await agent("a1"); return agent("a2") }, async () => { await agent("b1"); return agent("b2") }])`,
        {
          agent: (call) => {
            seen.push(call)
            return new Promise((resolve) => setTimeout(() => resolve(call.prompt), delays[call.prompt] ?? 0))
          },
        },
      ).then(() => Object.fromEntries(seen.map((call) => [call.prompt, call.key])))
    }
    const first = await keys({ a1: 30, b1: 0 })
    const second = await keys({ a1: 0, b1: 30 })
    expect(second).toEqual(first)
    expect(first.a2).not.toBe(first.b2)
  })

  test("makes clocks and randomness throw but keeps dated values", async () => {
    const { value } = await run(`
const errors = []
for (const fn of [() => Date.now(), () => new Date(), () => Date(), () => Math.random(), () => new (new Date(0).constructor)()])
  try { fn() } catch (e) { errors.push(e.message.split(" ")[0]) }
return { errors, iso: new Date(0).toISOString(), parsed: Date.parse("1970-01-02T00:00:00Z") }`)
    expect(value).toEqual({
      errors: ["Date.now()", "Date.now()", "Date.now()", "Math.random()", "Date.now()"],
      iso: "1970-01-01T00:00:00.000Z",
      parsed: 86_400_000,
    })
  })

  test("parallel and pipeline turn failures into null and log them; null short-circuits a pipeline", async () => {
    const { value, logs } = await run(`
const p = await parallel([() => agent("a"), () => agent("fail p"), () => 3])
const q = await pipeline([1, 2, 3], (n) => (n === 2 ? null : agent("s" + n)), (r) => (r === "r:s3" ? agent("fail q") : r + "!"))
return { p, q }`)
    expect(value).toEqual({ p: ["r:a", null, 3], q: ["r:s1!", null, null] })
    expect(logs).toEqual(["failure: parallel[1] failed: no fail p", "failure: pipeline[2] failed: no fail q"])
  })

  test("refuses bad arguments with Claude Code's messages", async () => {
    await expect(run("await parallel([agent('x')])")).rejects.toThrow(
      "parallel() expects an array of functions, not promises. Wrap each call: () => agent(...)",
    )
    await expect(run("await pipeline('x')")).rejects.toThrow("pipeline() expects an array as the first argument")
    await expect(run("await pipeline([1], 2)")).rejects.toThrow(
      "pipeline() stages must be functions: pipeline(items, item => ..., result => ...)",
    )
    await expect(run("await parallel(Array.from({ length: 4097 }, () => () => 1))")).rejects.toThrow("at most 4096")
    await expect(run("return () => 1")).rejects.toThrow("workflow result cannot be a function")
    await expect(run("for (let i = 0; i < 3; i++) await agent('x' + i)", { cap: 2 })).rejects.toThrow(
      "Workflow agent() call cap reached (2).",
    )
  })

  test("labels, phases and indexes agents in call order", async () => {
    const { calls, phases } = await run(`
phase("Find")
await agent("  a   long\\n prompt that keeps going well past sixty characters of text in total  ")
await parallel([() => agent("x", { label: " custom  label " }), () => agent("y", { phase: "Other" })])`)
    expect(calls.map((call) => [call.index, call.label, call.phase])).toEqual([
      [1, "a long prompt that keeps going well past sixty characters of", "Find"],
      [2, "custom label", "Find"],
      [3, "y", "Other"],
    ])
    expect(phases).toEqual(["Find"])
  })

  test("keys agents by lane so parallel slots match regardless of completion order", async () => {
    const order = (delays: number[]) => {
      const seen: WorkflowScript.AgentCall[] = []
      return run(
        `return await parallel([() => agent("a"), () => agent("b"), () => agent("c")]).then(() => agent("after"))`,
        {
          agent: (call) => {
            seen.push(call)
            return new Promise((resolve) => setTimeout(() => resolve(call.prompt), delays[call.index - 1] ?? 0))
          },
        },
      ).then(() => Object.fromEntries(seen.map((call) => [call.prompt, call.key])))
    }
    const first = await order([30, 0, 10])
    const second = await order([0, 30, 10])
    expect(Object.keys(first).toSorted()).toEqual(["a", "after", "b", "c"])
    expect(second).toEqual(first)
    const edited = await run(`await agent("changed"); return await agent("same")`).then(({ calls }) => calls[1]!.key)
    const original = await run(`await agent("original"); return await agent("same")`).then(({ calls }) => calls[1]!.key)
    expect(edited).not.toBe(original)
    const labelled = await run(`await agent("original", { label: "L", phase: "P" }); return await agent("same")`).then(
      ({ calls }) => calls[1]!.key,
    )
    expect(labelled).toBe(original)
  })

  test("runs a child workflow under a ▸ group, one level deep", async () => {
    const { value, calls, phases, logs } = await run(`return [await workflow("kid", 1), await workflow("kid", 2)]`)
    expect(value).toEqual(["r:child 1", "r:child 2"])
    expect(calls.map((call) => call.phase)).toEqual(["▸ kid", "▸ kid #2"])
    expect(phases).toEqual(["▸ kid", "▸ kid #2"])
    expect(logs).toContain("▸ running dynamic workflow kid")
    await expect(
      run(`return await workflow("kid")`, {
        child: async () => ({
          name: "kid",
          parsed: WorkflowScript.parse(
            `export const meta = { name: "c", description: "d" }\nreturn await workflow("x")`,
          ),
        }),
      }),
    ).rejects.toThrow("nesting is limited to one level")
  })

  test("routes console output to the log and exposes args and a null budget", async () => {
    const { value, logs } = await run(
      `console.log("hi", { a: 1 }); console.warn("careful"); console.error("bad"); return { args, total: budget.total, left: budget.remaining() }`,
      { args: { n: 1 } },
    )
    expect(logs).toEqual(['hi {"a":1}', "[warn] careful", "[error] bad"])
    expect(value).toEqual({ args: { n: 1 }, total: null, left: null })
  })

  test("never resolves agent() after the run is aborted and rejects the run", async () => {
    const controller = new AbortController()
    const pending = run(`await agent("a"); await agent("b"); return 1`, {
      signal: controller.signal,
      agent: async (call) => {
        controller.abort()
        return call.prompt
      },
    })
    await expect(pending).rejects.toThrow("Workflow aborted")
  })
})
