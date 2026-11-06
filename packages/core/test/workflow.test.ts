import { describe, expect, test } from "bun:test"
import { readFileSync, writeFileSync, mkdirSync, symlinkSync } from "fs"
import path from "path"
import { Effect, Fiber, Schedule } from "effect"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { Database } from "@plasma/core/database/database"
import { Bus } from "@plasma/core/bus"
import { Location } from "@plasma/core/location"
import { AbsolutePath } from "@plasma/core/schema"
import { Job } from "@plasma/core/job"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Form } from "@plasma/core/form"
import { Mailbox } from "@plasma/core/mailbox"
import { Session } from "@plasma/core/session"
import { SessionExecution } from "@plasma/core/session/execution"
import { Task } from "@plasma/core/task"
import { Workflow } from "@plasma/core/workflow"
import { WorkflowStore } from "@plasma/core/workflow/store"
import { tmpdirScoped } from "./fixture/tmpdir"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Job.node,
      Session.node,
      SessionExecution.node,
      LocationServiceMap.node,
      Task.node,
      Mailbox.node,
      Workflow.node,
    ]),
    [SessionExecution.node.replace(SessionExecution.noopLayer), Global.node.replace(tempGlobalLayer), offlineModels],
  ),
)

// Each shell step appends to a log, so the test can tell replayed steps (no new line) from executed ones.
const SCRIPT = `
export default {
  description: "test workflow",
  async run(ctx) {
    ctx.phase("Setup")
    await ctx.shell("echo setup >> log.txt", { id: "setup" })
    const value = await ctx.step("compute", async () => ({ answer: 42 }))
    ctx.phase("Gate")
    const checked = await ctx.verify({ id: "gate", commands: ["echo gate >> log.txt", "test -f ok.flag"] })
    if (!checked.ok) ctx.fail("gate failed")
    await ctx.shell("echo after >> log.txt", { id: "after" })
    await ctx.message("owner", "done " + value.answer)
    return { answer: value.answer }
  },
}
`

const SLOW = `
export default async (ctx) => {
  await ctx.shell("echo first >> log.txt", { id: "first" })
  await ctx.shell("echo slow >> log.txt; sleep 30", { id: "slow" })
  return "finished"
}
`

const lines = (dir: string) => readFileSync(path.join(dir, "log.txt"), "utf8").split("\n").filter(Boolean)

const settle = (workflows: Workflow.Interface, id: Workflow.RunID, status: Workflow.Run["status"][]) =>
  workflows.get(id).pipe(
    Effect.map((detail) => detail.run),
    Effect.repeat({ until: (run) => status.includes(run.status), schedule: Schedule.spaced("20 millis") }),
    Effect.timeout("20 seconds"),
  )

const setup = (script: string) =>
  Effect.gen(function* () {
    const dir = yield* tmpdirScoped()
    mkdirSync(path.join(dir.path, ".plasma", "workflows"), { recursive: true })
    writeFileSync(path.join(dir.path, ".plasma", "workflows", "check.ts"), script)
    const sessions = yield* Session.Service
    const session = yield* sessions.create({ location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }) })
    return { dir: dir.path, session }
  })

describe("Workflow", () => {
  test("parses JSON replies wrapped in prose or fences", () => {
    expect(Workflow.parseJson('{"a":1}')).toEqual({ a: 1 })
    expect(Workflow.parseJson('Here:\n```json\n{"a":[1,2]}\n```\nthanks')).toEqual({ a: [1, 2] })
    expect(Workflow.parseJson('Sure {"size":"small"} ok')).toEqual({ size: "small" })
    expect(Workflow.parseJson("no json")).toBeUndefined()
  })

  test("validates the JSON Schema subset workflow authors use", () => {
    const schema = {
      type: "object",
      required: ["a"],
      properties: { a: { type: "integer", minimum: 1 }, b: { enum: ["x", "y"] } },
    }
    expect(Workflow.validateJson(schema, { a: 1 })).toBeUndefined()
    expect(Workflow.validateJson(schema, { a: 0 })).toContain(">= 1")
    expect(Workflow.validateJson(schema, {})).toContain("required")
    expect(Workflow.validateJson(schema, { a: 1, b: "z" })).toContain("one of")
    expect(Workflow.validateJson({ type: "array", items: { type: "string" } }, ["a", 2])).toContain("[1]")
    expect(Workflow.validateJson({ anyOf: [{ type: "string" }, { type: "number" }] }, true)).toBeDefined()
    expect(Workflow.validateJson({ oneOf: [{ type: "number" }, { type: "integer" }] }, 2)).toContain("exactly one")
    expect(Workflow.validateJson({ type: "object", properties: { a: { type: "boolean" } } }, { a: "yes" })).toContain(
      "boolean",
    )
  })

  it.live("runs a dynamic script, keeps it on disk, and pre-creates its declared phases", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const script = `
export const meta = {
  name: "dynamic-check",
  description: "dynamic test",
  phases: [{ title: "Map" }, { title: "Verify" }],
}
export default async (ctx) => {
  ctx.phase("Map")
  const values = await ctx.pipeline([1, 2, 3],
    (value, item) => ctx.step("double." + item, async () => value * 2),
    (value, item) => ctx.step("plus." + item, async () => value + item),
  )
  ctx.phase("Verify")
  return { values }
}
`
      const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", script })
      const done = yield* settle(workflows, run.id, ["failed", "completed"])
      expect(done.error).toBeUndefined()
      expect(done.status).toBe("completed")
      expect(done.result).toEqual({ values: [3, 6, 9] })
      expect(done.workflow).toBe("dynamic-check")
      expect(done.source).toBe("dynamic")
      expect(done.path).toBeDefined()
      expect(readFileSync(done.path!, "utf8")).toContain("dynamic-check")

      const detail = yield* workflows.get(run.id)
      const phases = detail.steps.filter((step) => step.kind === "phase")
      expect(phases.map((step) => [step.title, step.state])).toEqual([
        ["Map", "completed"],
        ["Verify", "completed"],
      ])
      // Pipeline stages are persisted steps, so a resume can replay them.
      expect(detail.steps.filter((step) => step.id.startsWith("pipeline#1."))).toHaveLength(6)
    }),
  )

  it.live("rejects a dynamic script that does not load without recording a run", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const err = yield* workflows
        .start({ sessionID: session.id, workflow: "dynamic", script: "export default async () => {\n  const x = ;\n}" })
        .pipe(Effect.flip)
      expect(err._tag).toBe("Workflow.StartError")
      expect(err.message).toMatch(/2:\d+/)
      expect(yield* workflows.list({ sessionID: session.id })).toEqual([])
    }),
  )

  it.live("saves a dynamic run as a named project workflow", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "keeper" }\nexport default async () => "kept"`,
      })
      yield* settle(workflows, run.id, ["failed", "completed"])
      const saved = yield* workflows.save({ runID: run.id, scope: "project" })
      expect(saved).toMatchObject({ name: "keeper", source: "project" })
      expect(saved.path).toBe(path.join(dir, ".plasma", "workflows", "keeper.ts"))
      expect(readFileSync(saved.path!, "utf8")).toContain("kept")

      const definitions = yield* workflows.definitions(session.id)
      expect(definitions.some((item) => item.name === "keeper" && item.source === "project")).toBe(true)
      const again = yield* workflows.start({ sessionID: session.id, workflow: "keeper" })
      expect((yield* settle(workflows, again.id, ["failed", "completed"])).result).toBe("kept")
    }),
  )

  it.live("starts a named workflow only while its script still has the approved digest", () =>
    Effect.gen(function* () {
      const approved = `export default async () => "approved"`
      const { dir, session } = yield* setup(approved)
      const workflows = yield* Workflow.Service
      const read = yield* workflows.source(session.id, "check")
      expect(read.script).toBe(approved)
      expect(read.digest).toBe(new Bun.CryptoHasher("sha256").update(approved).digest("hex"))

      writeFileSync(path.join(dir, ".plasma", "workflows", "check.ts"), `export default async () => "swapped"`)
      const refused = yield* workflows
        .start({ sessionID: session.id, workflow: "check", digest: read.digest })
        .pipe(Effect.flip)
      expect(refused._tag).toBe("Workflow.StartError")
      expect(refused.message).toContain("changed since it was approved")

      const current = yield* workflows.source(session.id, "check")
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check", digest: current.digest })
      expect((yield* settle(workflows, run.id, ["failed", "completed"])).result).toBe("swapped")

      const builtin = yield* workflows.source(session.id, "ultra").pipe(Effect.flip)
      expect(builtin.message).toContain("built in")
    }),
  )

  it.live("refuses to save a run through a symlinked target", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({
        sessionID: session.id,
        workflow: "dynamic",
        script: `export const meta = { name: "linked" }\nexport default async () => "kept"`,
      })
      yield* settle(workflows, run.id, ["failed", "completed"])
      const outside = path.join(dir, "outside.ts")
      writeFileSync(outside, "untouched")
      mkdirSync(path.join(dir, ".plasma", "workflows"), { recursive: true })
      symlinkSync(outside, path.join(dir, ".plasma", "workflows", "linked.ts"))
      const err = yield* workflows.save({ runID: run.id, scope: "project" }).pipe(Effect.flip)
      expect(err._tag).toBe("Workflow.StartError")
      expect(err.message).toContain("Refusing to save through a symlink")
      expect(readFileSync(outside, "utf8")).toBe("untouched")
    }),
  )

  it.live("lists built-in and project workflows", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const names = (yield* workflows.definitions(session.id)).map((item) => `${item.source}:${item.name}`)
      expect(names).toContain("builtin:ultra")
      expect(names).toContain("project:check")
    }),
  )

  it.live("lists recent runs across sessions, newest first, capped by limit", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(`export default async () => "done"\n`)
      const sessions = yield* Session.Service
      const other = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir) }),
      })
      const workflows = yield* Workflow.Service
      const first = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      yield* settle(workflows, first.id, ["failed", "completed"])
      yield* Effect.sleep("10 millis")
      const second = yield* workflows.start({ sessionID: other.id, workflow: "check" })
      yield* settle(workflows, second.id, ["failed", "completed"])

      expect((yield* workflows.list({ limit: 10 })).map((run) => run.id)).toEqual([second.id, first.id])
      expect((yield* workflows.list({ sessionID: session.id, limit: 10 })).map((run) => run.id)).toEqual([first.id])
      expect((yield* workflows.list({ limit: 1 })).map((run) => run.id)).toEqual([second.id])
    }),
  )

  it.live("fails at a failing gate, then retries from that step without redoing finished steps", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      const failed = yield* settle(workflows, run.id, ["failed", "completed"])
      expect(failed.status).toBe("failed")
      expect(failed.error).toContain("gate failed")
      expect(lines(dir)).toEqual(["setup", "gate"])
      const gate = (yield* workflows.get(run.id)).steps.find((step) => step.id === "gate")
      expect(gate?.state).toBe("failed")
      expect(gate?.result).toMatchObject({ ok: false })

      writeFileSync(path.join(dir, "ok.flag"), "")
      yield* workflows.retry(run.id)
      const done = yield* settle(workflows, run.id, ["failed", "completed"])
      expect(done.status).toBe("completed")
      expect(done.result).toEqual({ answer: 42 })
      // setup and compute replayed; the gate ran again; the rest ran once.
      expect(lines(dir)).toEqual(["setup", "gate", "gate", "after"])
      const detail = yield* workflows.get(run.id)
      expect(detail.steps.find((step) => step.id === "setup")?.attempt).toBe(1)
      expect(detail.steps.find((step) => step.id === "gate")?.attempt).toBe(2)
      expect(detail.steps.filter((step) => step.kind === "phase").map((step) => step.title)).toEqual(["Setup", "Gate"])

      const mailbox = yield* Mailbox.Service
      const messages = yield* mailbox.list({ to: session.id })
      expect(messages).toHaveLength(2)
      expect(messages[0]?.text).toContain("gate failed")
      expect(messages[1]).toMatchObject({ from: `workflow:${run.id}`, kind: "result", text: "done 42" })
    }),
  )

  it.live(
    "pauses mid-step, marks the step interrupted, and resumes it",
    () =>
      Effect.gen(function* () {
        const { dir, session } = yield* setup(SLOW)
        const workflows = yield* Workflow.Service
        const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
        yield* workflows.get(run.id).pipe(
          Effect.repeat({
            until: (detail) => detail.steps.some((step) => step.id === "slow" && step.state === "running"),
            schedule: Schedule.spaced("20 millis"),
          }),
          Effect.timeout("10 seconds"),
        )
        yield* Effect.sync(() => (lines(dir).includes("slow") ? true : undefined)).pipe(
          Effect.repeat({ until: (found) => found === true, schedule: Schedule.spaced("20 millis") }),
          Effect.timeout("10 seconds"),
        )
        const paused = yield* workflows.pause(run.id)
        expect(paused.status).toBe("paused")
        const detail = yield* workflows.get(run.id)
        expect(detail.run.status).toBe("paused")
        expect(detail.steps.find((step) => step.id === "slow")?.state).toBe("interrupted")
        expect(detail.steps.find((step) => step.id === "first")?.state).toBe("completed")

        // Only one run at a time per session.
        const second = yield* workflows.start({ sessionID: session.id, workflow: "check" }).pipe(Effect.flip)
        expect(second._tag).toBe("Workflow.StartError")

        yield* workflows.resume(run.id)
        yield* Effect.sync(() => lines(dir)).pipe(
          Effect.repeat({ until: (found) => found.length === 3, schedule: Schedule.spaced("20 millis") }),
          Effect.timeout("10 seconds"),
        )
        expect(lines(dir)).toEqual(["first", "slow", "slow"])
        const cancelled = yield* workflows.cancel(run.id)
        expect(cancelled.status).toBe("cancelled")
        expect((yield* workflows.get(run.id)).steps.find((step) => step.id === "slow")?.state).toBe("cancelled")
      }),
    30_000,
  )

  it.live(
    "leaves runs a user paused untouched",
    () =>
      Effect.gen(function* () {
        const { session } = yield* setup(SLOW)
        const workflows = yield* Workflow.Service
        const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
        yield* workflows.get(run.id).pipe(
          Effect.repeat({
            until: (detail) => detail.steps.some((step) => step.id === "slow" && step.state === "running"),
            schedule: Schedule.spaced("20 millis"),
          }),
          Effect.timeout("10 seconds"),
        )
        yield* workflows.pause(run.id)
        yield* workflows.resumeRestarted
        expect((yield* workflows.get(run.id)).run.status).toBe("paused")
        yield* workflows.cancel(run.id)
      }),
    30_000,
  )

  it.live("a restart sweep pauses running runs and interrupts their steps", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SLOW)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      yield* workflows.get(run.id).pipe(
        Effect.repeat({
          until: (detail) => detail.steps.some((step) => step.id === "slow" && step.state === "running"),
          schedule: Schedule.spaced("20 millis"),
        }),
        Effect.timeout("10 seconds"),
      )
      const { db } = yield* Database.Service
      yield* WorkflowStore.interruptAll(db)
      const detail = yield* workflows.get(run.id)
      expect(detail.run.status).toBe("paused")
      expect(detail.run.reason).toContain("restarted")
      expect(detail.steps.find((step) => step.id === "slow")?.state).toBe("interrupted")
      const busy = yield* workflows.start({ sessionID: session.id, workflow: "check" }).pipe(Effect.flip)
      expect(busy.message).toContain("resume or cancel it from the workflow page")
      const resumed = yield* workflows.resume(run.id)
      expect(resumed.status).toBe("running")
      yield* workflows.cancel(run.id)
    }),
  )

  it.live("runs a script that only calls workflow(name, fn)", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(`workflow("check", async (ctx) => (await ctx.shell("echo hi")).output.trim())`)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      const done = yield* settle(workflows, run.id, ["failed", "completed"])
      expect(done.error).toBeUndefined()
      expect(done.result).toBe("hi")
    }),
  )

  it.live("rejects a script that does not load without recording a run, keeping the error position", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(`export default async (ctx) => {\n  const x = ;\n}\n`)
      const workflows = yield* Workflow.Service
      const err = yield* workflows.start({ sessionID: session.id, workflow: "check" }).pipe(Effect.flip)
      expect(err._tag).toBe("Workflow.StartError")
      expect(err.message).toMatch(/2:\d+/)
      expect(yield* workflows.list({ sessionID: session.id })).toEqual([])
    }),
  )

  it.live("rejects ultra without an objective without recording a run", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const err = yield* workflows.start({ sessionID: session.id, workflow: "ultra", input: "  " }).pipe(Effect.flip)
      expect(err.message).toContain("Start the ultra workflow")
      expect(yield* workflows.list({ sessionID: session.id })).toEqual([])
    }),
  )

  it.live("tells the owner when a run fails", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(`export default async (ctx) => ctx.fail("boom")`)
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      expect((yield* settle(workflows, run.id, ["failed", "completed"])).status).toBe("failed")
      const mailbox = yield* Mailbox.Service
      const messages = yield* mailbox.list({ to: session.id })
      expect(messages).toHaveLength(1)
      expect(messages[0]?.text).toContain("boom")
    }),
  )

  it.live("reads descriptions of project workflows", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const found = (yield* workflows.definitions(session.id)).find((item) => item.name === "check")
      expect(found?.description).toBe("test workflow")
    }),
  )

  it.live("lists phases a project workflow declares and degrades broken scripts", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(SCRIPT)
      const workflowsDir = path.join(dir, ".plasma", "workflows")
      writeFileSync(
        path.join(workflowsDir, "phased.ts"),
        `export const meta = { phases: ["Map", { title: "Verify", detail: "check the result" }] }\nexport default async () => "ok"\n`,
      )
      writeFileSync(path.join(workflowsDir, "plain.ts"), `export default async () => "ok"\n`)
      writeFileSync(path.join(workflowsDir, "broken.ts"), `export default async () => {\n  const x = ;\n}\n`)
      const workflows = yield* Workflow.Service
      const found = yield* workflows.definitions(session.id)
      expect(found.find((item) => item.name === "phased")?.phases).toEqual([
        { title: "Map" },
        { title: "Verify", detail: "check the result" },
      ])
      expect(found.find((item) => item.name === "plain")).not.toHaveProperty("phases")
      expect(found.find((item) => item.name === "broken")).not.toHaveProperty("phases")
    }),
  )

  it.live("reloads helpers a script imports", () =>
    Effect.gen(function* () {
      const { dir, session } = yield* setup(`import { value } from "./lib/value.ts"\nexport default async () => value`)
      mkdirSync(path.join(dir, ".plasma", "workflows", "lib"))
      const lib = path.join(dir, ".plasma", "workflows", "lib", "value.ts")
      writeFileSync(lib, `export const value = 1`)
      const workflows = yield* Workflow.Service
      const first = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      expect((yield* settle(workflows, first.id, ["failed", "completed"])).result).toBe(1)
      writeFileSync(lib, `export const value = 2`)
      const second = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      expect((yield* settle(workflows, second.id, ["failed", "completed"])).result).toBe(2)
    }),
  )

  it.live("pauses instead of rejecting when an approval is dismissed", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(
        `export default async (ctx) => (await ctx.approve({ id: "ok", title: "Ship?", message: "ship it" })) ? "yes" : "no"`,
      )
      const workflows = yield* Workflow.Service
      const run = yield* workflows.start({ sessionID: session.id, workflow: "check" })
      yield* settle(workflows, run.id, ["waiting"])
      const locations = yield* LocationServiceMap.Service
      const forms = Form.Service.use((svc) => svc.list({ sessionID: session.id })).pipe(
        Effect.provide(locations.get(session.location)),
      )
      const pending = yield* forms.pipe(
        Effect.repeat({ until: (list) => list.length > 0, schedule: Schedule.spaced("20 millis") }),
        Effect.timeout("10 seconds"),
      )
      const field = pending[0]?.fields[0]
      expect(field?.type === "string" && field.options?.[0]?.value).toBe("reject")
      yield* Form.Service.use((svc) => svc.cancel(pending[0]!.id)).pipe(Effect.provide(locations.get(session.location)))
      const paused = yield* settle(workflows, run.id, ["paused", "failed", "completed"])
      expect(paused.status).toBe("paused")
      expect((yield* workflows.get(run.id)).steps.find((step) => step.id === "ok")?.state).toBe("interrupted")
      yield* workflows.cancel(run.id)
    }),
  )
})

describe("Task", () => {
  it.live("blocks dependents until their dependencies complete", () =>
    Effect.gen(function* () {
      const sessions = yield* Session.Service
      const dir = yield* tmpdirScoped()
      const lead = yield* sessions.create({ location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }) })
      const tasks = yield* Task.Service
      const first = yield* tasks.create({ title: "first", parentID: lead.id })
      const second = yield* tasks.create({ title: "second", parentID: lead.id, dependencies: [first.id] })
      expect(first.status).toBe("ready")
      expect(second.status).toBe("blocked")
      const blocked = yield* tasks.start(second.id, {}).pipe(Effect.flip)
      expect(blocked.message).toContain("blocked")

      const claimed = yield* tasks.claim(first.id, "alice")
      expect(claimed).toMatchObject({ status: "running", owner: "alice" })
      const taken = yield* tasks.claim(first.id, "bob").pipe(Effect.flip)
      expect(taken.message).toContain("alice")

      const waiter = yield* tasks.wait(first.id).pipe(Effect.forkChild({ startImmediately: true }))
      yield* tasks.complete(first.id, "done")
      const settled = yield* Fiber.await(waiter)
      expect(settled._tag === "Success" && settled.value.status).toBe("completed")
      expect((yield* tasks.get(second.id)).status).toBe("ready")

      yield* tasks.fail(second.id, { error: "nope" })
      expect(yield* tasks.get(second.id)).toMatchObject({ status: "failed", error: "nope" })
      expect((yield* tasks.list({ parentID: lead.id })).map((task) => task.title)).toEqual(["first", "second"])
    }),
  )

  it.live("lists nested tasks under the root session", () =>
    Effect.gen(function* () {
      const sessions = yield* Session.Service
      const dir = yield* tmpdirScoped()
      const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
      const lead = yield* sessions.create({ location })
      const child = yield* sessions.create({ location })
      const tasks = yield* Task.Service
      yield* tasks.create({ title: "child", parentID: lead.id, sessionID: child.id })
      yield* tasks.create({ title: "grandchild", parentID: child.id })
      yield* tasks.create({ title: "other", parentID: (yield* sessions.create({ location })).id })
      expect((yield* tasks.list({ rootID: lead.id })).map((task) => task.title)).toEqual(["child", "grandchild"])
    }),
  )
})
