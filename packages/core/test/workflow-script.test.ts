import { describe, expect } from "bun:test"
import { mkdirSync, readFileSync, writeFileSync } from "fs"
import path from "path"
import { Effect, Layer, Schedule } from "effect"
import { LanguageModel } from "@plasma/ai"
import { OpenAIChat } from "@plasma/ai/protocols"
import { TestLLM } from "@plasma/ai/testing"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { LayerNodePlatform } from "@plasma/core/effect/app-node-platform"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { Database } from "@plasma/core/database/database"
import { Bus } from "@plasma/core/bus"
import { Location } from "@plasma/core/location"
import { AbsolutePath } from "@plasma/core/schema"
import { Job } from "@plasma/core/job"
import { KV } from "@plasma/core/kv"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Mailbox } from "@plasma/core/mailbox"
import { Session } from "@plasma/core/session"
import { SessionExecution } from "@plasma/core/session/execution"
import { SessionRestart } from "@plasma/core/session/execution/restart"
import { SessionRunnerModel } from "@plasma/core/session/runner/model"
import { SessionStore } from "@plasma/core/session/store"
import { Task } from "@plasma/core/task"
import { Workflow } from "@plasma/core/workflow"
import { tmpdirScoped } from "./fixture/tmpdir"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { testEffect } from "./lib/effect"

// Agents echo the text inside `ECHO[...]` in their prompt; prompts with `HANG` never answer, so they stay running.
const llm = TestLLM.testLayer({ fallback: TestLLM.text("done", "done") })

const it = testEffect(
  Layer.merge(
    llm,
    AppNodeBuilder.build(
      LayerNode.group([
        Database.node,
        Bus.node,
        Job.node,
        Task.node,
        SessionStore.node,
        Session.node,
        SessionExecution.node,
        SessionRestart.node,
        KV.node,
        LocationServiceMap.node,
        Mailbox.node,
        Workflow.node,
      ]),
      [
        Global.node.replace(tempGlobalLayer),
        offlineModels,
        LayerNodePlatform.llmClient.replace(llm),
        SessionRunnerModel.node.replace(
          Layer.succeed(SessionRunnerModel.Service, {
            resolve: () =>
              Effect.succeed(
                SessionRunnerModel.resolved(
                  LanguageModel.make({ id: "child", provider: "test", route: OpenAIChat.route }),
                  {
                    capabilities: { tools: true, input: ["text"], output: ["text"] },
                    cost: [],
                    limit: { context: 200_000, output: 32_000 },
                  },
                ),
              ),
          }),
        ),
      ],
    ),
  ),
)

const serve = Effect.gen(function* () {
  const test = yield* TestLLM.Test
  yield* test.serve((request) => {
    const text = JSON.stringify(request.messages)
    if (text.includes("HANG")) return TestLLM.hangAfter()
    const echo = /ECHO\[(.*?)\]/.exec(text.replaceAll('\\"', '"'))?.[1]
    return TestLLM.text(echo ?? "done", "reply")
  })
  return test
})

// Like `serve`, but `HANG` prompts only hang while `hang.on` is set.
const switchable = Effect.gen(function* () {
  const test = yield* TestLLM.Test
  const hang = { on: true }
  yield* test.serve((request) => {
    const text = JSON.stringify(request.messages)
    if (hang.on && text.includes("HANG")) return TestLLM.hangAfter()
    const echo = /ECHO\[(.*?)\]/.exec(text.replaceAll('\\"', '"'))?.[1]
    return TestLLM.text(echo ?? "done", "reply")
  })
  return hang
})

const setup = (config?: object) =>
  Effect.gen(function* () {
    const dir = yield* tmpdirScoped()
    if (config) writeFileSync(path.join(dir.path, "plasma.json"), JSON.stringify(config))
    mkdirSync(path.join(dir.path, ".plasma", "workflows"), { recursive: true })
    const sessions = yield* Session.Service
    const session = yield* sessions.create({ location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }) })
    return { dir: dir.path, session, workflows: yield* Workflow.Service }
  })

const settle = (workflows: Workflow.Interface, id: Workflow.RunID, status: Workflow.Run["status"][]) =>
  workflows
    .get(id)
    .pipe(
      Effect.repeat({ until: (detail) => status.includes(detail.run.status), schedule: Schedule.spaced("20 millis") }),
      Effect.timeout("20 seconds"),
    )

const until = <A, E, R>(effect: Effect.Effect<A, E, R>, done: (value: A) => boolean) =>
  effect.pipe(Effect.repeat({ until: done, schedule: Schedule.spaced("20 millis") }), Effect.timeout("20 seconds"))

const agents = (detail: Workflow.Detail) =>
  detail.steps.filter((step) => step.kind === "task").toSorted((a, b) => (a.index ?? 0) - (b.index ?? 0))

const SCRIPT = `export const meta = {
  name: "fan-out",
  description: "Fan out echo agents",
  phases: [{ title: "Find" }, { title: "Check" }],
}
phase("Find")
const first = await agent("ECHO[one]")
const found = await parallel([() => agent("ECHO[two]", { label: "second" }), () => agent("ECHO[three]")])
phase("Check")
const checked = await pipeline(["a", "b"], (item) => (item === "b" ? null : agent("ECHO[item-" + item + "]")), (value) => value + "!")
const data = await agent('ECHO[{"ok":"yes"}]', { schema: { type: "object", properties: { ok: { type: "string" } }, required: ["ok"] } })
return { first, found, checked, data, args }
`

describe("script workflows", () => {
  it.live("runs agents, records their phase, order and label, and notifies the owner with the result", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup()
      const mailbox = yield* Mailbox.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", script: SCRIPT, args: { n: 1 } })
      expect(run.description).toBe("Fan out echo agents")
      expect(run.path).toEndWith(`fan-out-${run.id}.js`)
      const detail = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(detail.run.error).toBeUndefined()
      expect(detail.run.result).toEqual({
        first: "one",
        found: ["two", "three"],
        checked: ["item-a!", null],
        data: { ok: "yes" },
        args: { n: 1 },
      })
      const rows = agents(detail)
      expect(rows.map((step) => [step.index, step.title, step.phase, step.state])).toEqual([
        [1, "ECHO[one]", "Find", "completed"],
        [2, "second", "Find", "completed"],
        [3, "ECHO[three]", "Find", "completed"],
        [4, "ECHO[item-a]", "Check", "completed"],
        [5, 'ECHO[{"ok":"yes"}]', "Check", "completed"],
      ])
      expect(rows.every((step) => step.model === "test/child")).toBe(true)
      expect(rows.every((step) => step.cached !== true && step.time.started !== undefined)).toBe(true)
      expect(detail.steps.filter((step) => step.kind === "phase").map((step) => step.title)).toEqual(["Find", "Check"])

      const inbox = yield* until(mailbox.list({ to: session.id }), (items) => items.length > 0)
      expect(inbox[0]?.text).toBe('Dynamic workflow "Fan out echo agents" completed')
    }),
  )

  it.live("replays the unchanged prefix from the journal and runs everything after the first change live", () =>
    Effect.gen(function* () {
      yield* serve
      const { dir, session, workflows } = yield* setup()
      const file = path.join(dir, "flow.js")
      const script = (last: string) =>
        `export const meta = { name: "journal", description: "journal test" }
const a = await agent("ECHO[a]")
const fan = await parallel([() => agent("ECHO[b]"), () => agent("ECHO[c]")])
const d = await agent("ECHO[${last}]")
return [a, ...fan, d]`
      writeFileSync(file, script("d"))
      const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", path: file })
      yield* settle(workflows, run.id, ["completed"])

      writeFileSync(file, script("e"))
      yield* workflows.relaunch({ runID: run.id, path: file })
      const resumed = yield* settle(workflows, run.id, ["completed"])
      expect(resumed.run.result).toEqual(["a", "b", "c", "e"])
      const cached = Object.fromEntries(agents(resumed).map((step) => [step.title, step.cached === true]))
      expect(cached).toEqual({ "ECHO[a]": true, "ECHO[b]": true, "ECHO[c]": true, "ECHO[e]": false })
      expect(agents(resumed).map((step) => step.index)).toEqual([1, 2, 3, 4])
      expect(resumed.steps.find((step) => step.title === "ECHO[d]")?.kind).toBe("step")

      writeFileSync(file, script("e").replace('agent("ECHO[a]")', 'agent("ECHO[z]")'))
      yield* workflows.relaunch({ runID: run.id, path: file })
      const edited = yield* settle(workflows, run.id, ["completed"])
      const live = agents(edited).filter((step) => step.time.updated >= (resumed.run.time.completed ?? 0))
      expect(live.filter((step) => step.cached).map((step) => step.title)).toEqual([])
      expect(edited.run.result).toEqual(["z", "b", "c", "e"])
    }),
  )

  it.live("queues agents beyond the concurrency gate as pending, and a skipped agent resolves null", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup({ workflow: { max_parallel: 1 } })
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "gate", description: "gate test" }
return await parallel([() => agent("HANG one", { label: "slow" }), () => agent("ECHO[two]", { label: "queued" })])`,
      })
      const waiting = yield* until(workflows.get(run.id), (detail) => {
        const rows = agents(detail)
        return rows.length === 2 && rows[0]?.state === "running"
      })
      const queued = agents(waiting)[1]!
      expect(queued.state).toBe("pending")
      expect(queued.time.started).toBeUndefined()

      const skipped = yield* workflows.skip(run.id, agents(waiting)[0]!.id)
      expect(skipped.kind).toBe("task")
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.result).toEqual([null, "two"])
      const slow = agents(done)[0]!
      expect(slow.skipped).toBe(true)
      expect(slow.state).toBe("cancelled")
      expect(slow.error).toBe("skipped by user")
    }),
  )

  it.live("stops agents the script left running when it returns, and their timers", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup()
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "loose", description: "loose test" }
agent("HANG loose", { label: "loose" })
setTimeout(() => agent("ECHO[late]", { label: "late" }), 300)
return await agent("ECHO[main]", { label: "main" })`,
      })
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.result).toBe("main")
      expect(agents(done).find((step) => step.title === "loose")?.state).toBe("interrupted")
      yield* Effect.sleep("600 millis")
      const later = yield* workflows.get(run.id)
      expect(agents(later).map((step) => [step.title, step.state])).toEqual([
        ["loose", "interrupted"],
        ["main", "completed"],
      ])
    }),
  )

  it.live("pauses only after in-flight agents settle, so an immediate resume continues them", () =>
    Effect.gen(function* () {
      const hang = yield* switchable
      const { session, workflows } = yield* setup()
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "pause", description: "pause test" }
return await agent("HANG ECHO[slow]", { label: "slow" })`,
      })
      yield* until(workflows.get(run.id), (detail) => agents(detail)[0]?.state === "running")
      yield* workflows.pause(run.id)
      const paused = yield* workflows.get(run.id)
      expect(paused.run.status).toBe("paused")
      expect(agents(paused)[0]?.state).toBe("interrupted")
      hang.on = false
      yield* workflows.resume(run.id)
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.result).toBe("slow")
      expect(agents(done).map((step) => step.state)).toEqual(["completed"])
    }),
  )

  it.live("serves finished pipeline agents from the journal after a stop and a resume", () =>
    Effect.gen(function* () {
      const hang = yield* switchable
      const { session, workflows } = yield* setup({ workflow: { max_parallel: 4 } })
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "pipe", description: "pipe test" }
return await pipeline([0, 1, 2, 3, 4, 5, 6, 7],
  (i) => agent((i === 2 || i === 3 ? "HANG " : "") + "ECHO[s1-" + i + "]", { label: "one " + i }),
  (value, i) => agent("ECHO[" + value + "-s2]", { label: "two " + i }))`,
      })
      yield* until(
        workflows.get(run.id),
        (detail) =>
          agents(detail).filter((step) => step.title.startsWith("two ") && step.state === "completed").length === 6,
      )
      yield* workflows.cancel(run.id)
      hang.on = false
      yield* workflows.relaunch({ runID: run.id })
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.result).toEqual([0, 1, 2, 3, 4, 5, 6, 7].map((i) => `s1-${i}-s2`))
      const cached = Object.fromEntries(agents(done).map((step) => [step.title, step.cached === true]))
      for (const i of [0, 1, 4, 5, 6, 7]) {
        expect(cached[`one ${i}`]).toBe(true)
        expect(cached[`two ${i}`]).toBe(true)
      }
      for (const i of [2, 3]) {
        expect(cached[`one ${i}`]).toBe(false)
        expect(cached[`two ${i}`]).toBe(false)
      }
    }),
  )

  it.live("skips an agent whose skip lands while it launches", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup()
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "early", description: "early skip" }
return await agent("HANG early", { label: "early" })`,
      })
      const waiting = yield* until(workflows.get(run.id), (detail) => agents(detail).length === 1)
      yield* workflows.skip(run.id, agents(waiting)[0]!.id)
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.status).toBe("completed")
      expect(done.run.result ?? null).toBeNull()
      expect(agents(done)[0]?.skipped).toBe(true)
    }),
  )

  it.live("refuses to skip an agent of a module workflow", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup()
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export default async (ctx) => ctx.task({ id: "t", title: "t", prompt: "HANG module" })`,
      })
      const waiting = yield* until(workflows.get(run.id), (detail) =>
        detail.steps.some((step) => step.kind === "task" && step.state === "running"),
      )
      const step = waiting.steps.find((item) => item.kind === "task")!
      const error = yield* workflows.skip(run.id, step.id).pipe(Effect.flip)
      expect(error.message).toContain("only script workflow agents can be skipped")
      yield* workflows.cancel(run.id)
    }),
  )

  it.live("keeps args null and resolves a relative script path against the session directory", () =>
    Effect.gen(function* () {
      yield* serve
      const { dir, session, workflows } = yield* setup()
      writeFileSync(
        path.join(dir, "flow.js"),
        `export const meta = { name: "nulls", description: "null args" }
return { isNull: args === null, kind: typeof args }`,
      )
      const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", path: "flow.js", args: null })
      expect(run.path).toBe(path.join(dir, "flow.js"))
      expect(run.args).toBeNull()
      const done = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(done.run.result).toEqual({ isNull: true, kind: "object" })
    }),
  )

  it.live("fails a run with the script's error and keeps its determinism shim", () =>
    Effect.gen(function* () {
      yield* serve
      const { session, workflows } = yield* setup()
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "clock", description: "clock test" }
Date.now()`,
      })
      const detail = yield* settle(workflows, run.id, ["failed"])
      expect(detail.run.error).toBe(
        "Error: Date.now() / new Date() are unavailable in workflow scripts (breaks resume). Stamp results after the workflow returns, or pass timestamps via args.",
      )
    }),
  )

  it.live("rejects an invalid script without recording a run", () =>
    Effect.gen(function* () {
      const { session, workflows } = yield* setup()
      const error = yield* workflows
        .start({
          sessionID: session.id,
          workflow: "dynamic",
          script: `const x = 1\nexport const meta = { name: "late", description: "d" }`,
        })
        .pipe(Effect.flip)
      expect(error.message).toBe(
        "Invalid workflow script: `export const meta = { name, description, phases }` must be the FIRST statement in the script",
      )
      expect(yield* workflows.list({ sessionID: session.id })).toEqual([])
    }),
  )

  it.live("runs a saved workflow inline under a ▸ group and saves script runs as .js without overwriting", () =>
    Effect.gen(function* () {
      yield* serve
      const { dir, session, workflows } = yield* setup()
      writeFileSync(
        path.join(dir, ".plasma", "workflows", "child.js"),
        `export const meta = { name: "child", description: "child flow" }
phase("ignored")
return await agent("ECHO[" + args.word + "]")`,
      )
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "Parent Flow", description: "nests a child" }
return [await workflow("child", { word: "kid" }), await workflow("child", { word: "again" })]`,
      })
      const detail = yield* settle(workflows, run.id, ["completed", "failed"])
      expect(detail.run.result).toEqual(["kid", "again"])
      expect(agents(detail).map((step) => step.phase)).toEqual(["▸ child", "▸ child #2"])

      const saved = yield* workflows.save({ runID: run.id, scope: "project" })
      expect(saved.path).toBe(path.join(dir, ".plasma", "workflows", "parent-flow.js"))
      expect(readFileSync(saved.path!, "utf8")).toContain('name: "Parent Flow"')
      const again = yield* workflows.save({ runID: run.id, scope: "project" }).pipe(Effect.flip)
      expect(again.message).toBe(
        `Dynamic workflow "parent-flow" already exists at ${saved.path}. Use a different name or overwrite.`,
      )
      expect((yield* workflows.save({ runID: run.id, scope: "project", overwrite: true })).path).toBe(saved.path)
      const defs = yield* workflows.definitions(session.id)
      expect(defs.find((def) => def.name === "parent-flow")?.description).toBe("nests a child")
    }),
  )
})
