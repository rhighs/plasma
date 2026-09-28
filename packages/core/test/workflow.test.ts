import { describe, expect, test } from "bun:test"
import { readFileSync, writeFileSync, mkdirSync } from "fs"
import path from "path"
import { Effect, Fiber, Schedule } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { Database } from "@supercode/core/database/database"
import { Bus } from "@supercode/core/bus"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Job } from "@supercode/core/job"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Mailbox } from "@supercode/core/mailbox"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { Task } from "@supercode/core/task"
import { Workflow } from "@supercode/core/workflow"
import { WorkflowStore } from "@supercode/core/workflow/store"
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
    [
      SessionExecution.node.replace(SessionExecution.noopLayer),
      Global.node.replace(tempGlobalLayer),
      offlineModels,
    ],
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

const lines = (dir: string) =>
  readFileSync(path.join(dir, "log.txt"), "utf8")
    .split("\n")
    .filter(Boolean)

const settle = (workflows: Workflow.Interface, id: Workflow.RunID, status: Workflow.Run["status"][]) =>
  workflows.get(id).pipe(
    Effect.map((detail) => detail.run),
    Effect.repeat({ until: (run) => status.includes(run.status), schedule: Schedule.spaced("20 millis") }),
    Effect.timeout("20 seconds"),
  )

const setup = (script: string) =>
  Effect.gen(function* () {
    const dir = yield* tmpdirScoped()
    mkdirSync(path.join(dir.path, ".supercode", "workflows"), { recursive: true })
    writeFileSync(path.join(dir.path, ".supercode", "workflows", "check.ts"), script)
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

  it.live("lists built-in and project workflows", () =>
    Effect.gen(function* () {
      const { session } = yield* setup(SCRIPT)
      const workflows = yield* Workflow.Service
      const names = (yield* workflows.definitions(session.id)).map((item) => `${item.source}:${item.name}`)
      expect(names).toContain("builtin:ultra")
      expect(names).toContain("project:check")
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
      expect(messages).toHaveLength(1)
      expect(messages[0]).toMatchObject({ from: `workflow:${run.id}`, kind: "result", text: "done 42" })
    }),
  )

  it.live("pauses mid-step, marks the step interrupted, and resumes it", () =>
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
})
