import { describe, expect } from "bun:test"
import { sql } from "drizzle-orm"
import { Deferred, Effect, Layer, Schedule } from "effect"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { makeGlobalNode } from "@plasma/util/effect/app-node"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { Bus } from "@plasma/core/bus"
import { Database } from "@plasma/core/database/database"
import { Job } from "@plasma/core/job"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Mailbox } from "@plasma/core/mailbox"
import { AbsolutePath } from "@plasma/core/schema"
import { Session } from "@plasma/core/session"
import { SessionEvent } from "@plasma/core/session/event"
import { SessionExecution } from "@plasma/core/session/execution"
import { SessionStore } from "@plasma/core/session/store"
import { Task } from "@plasma/core/task"
import { Workflow } from "@plasma/core/workflow"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

// An agent whose child Session is titled "hang" runs until its Session is interrupted, like a real turn.
const hangingExecution = makeGlobalNode({
  service: SessionExecution.Service,
  layer: Layer.effect(
    SessionExecution.Service,
    Effect.gen(function* () {
      const store = yield* SessionStore.Service
      const bus = yield* Bus.Service
      const active = new Set<string>()
      const stops = new Map<string, Deferred.Deferred<void>>()
      return SessionExecution.Service.of({
        active: Effect.sync(() => new Set(active as never)),
        isActive: (id) => Effect.sync(() => active.has(id)),
        resume: (id) =>
          Effect.gen(function* () {
            const session = yield* store.get(id)
            if (!session?.title?.includes("hang")) return
            active.add(id)
            const stop = yield* Deferred.make<void>()
            stops.set(id, stop)
            yield* Deferred.await(stop)
            return yield* Effect.interrupt
          }),
        reserveRecovery: () => Effect.succeed(undefined),
        wake: () => Effect.void,
        interrupt: (id) =>
          Effect.gen(function* () {
            const found = active.delete(id)
            yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: id, reason: "user" })
            const stop = stops.get(id)
            if (stop) yield* Deferred.succeed(stop, undefined)
            return found
          }),
        awaitIdle: () => Effect.void,
      })
    }),
  ),
  deps: [SessionStore.node, Bus.node],
})

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Job.node,
      Session.node,
      SessionStore.node,
      SessionExecution.node,
      LocationServiceMap.node,
      Task.node,
      Mailbox.node,
      Workflow.node,
    ]),
    [SessionExecution.node.replace(hangingExecution), Global.node.replace(tempGlobalLayer), offlineModels],
  ),
)

const setup = Effect.gen(function* () {
  const dir = yield* tmpdirScoped()
  const sessions = yield* Session.Service
  const session = yield* sessions.create({ location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }) })
  return { dir: dir.path, session }
})

const settle = (workflows: Workflow.Interface, id: Workflow.RunID, status: Workflow.Run["status"][]) =>
  workflows.get(id).pipe(
    Effect.map((detail) => detail.run),
    Effect.repeat({ until: (run) => status.includes(run.status), schedule: Schedule.spaced("20 millis") }),
    Effect.timeout("10 seconds"),
  )

const STEP_WRITE = `
export const meta = { name: "step-write", description: "a step write fails" }
export default async (ctx) => {
  await ctx.step("first", async () => 1)
  await ctx.shell("sleep 1", { id: "slow" })
  return "done"
}
`

const CANCELLED_AGENT = `
export const meta = { name: "cancelled-agent", description: "its running agent is cancelled" }
const first = await agent("work", { label: "hang" })
const second = await agent("later", { label: "later" })
return { first, second }
`

describe("Workflow settlement", () => {
  it.live(
    "ends the run failed when a step write fails",
    () =>
      Effect.gen(function* () {
        const { session } = yield* setup
        const workflows = yield* Workflow.Service
        const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", script: STEP_WRITE })
        yield* workflows.get(run.id).pipe(
          Effect.repeat({
            until: (detail) => detail.steps.some((step) => step.id === "slow" && step.state === "running"),
            schedule: Schedule.spaced("20 millis"),
          }),
          Effect.timeout("10 seconds"),
        )
        const { db } = yield* Database.Service
        // The step's completion write, and every other write, now fails with SQLITE_READONLY.
        yield* db.run(sql`PRAGMA query_only = ON`)
        const failed = yield* settle(workflows, run.id, ["failed"]).pipe(
          Effect.ensuring(db.run(sql`PRAGMA query_only = OFF`).pipe(Effect.ignore)),
        )
        expect(failed.error).toContain("attempt to write a readonly database")
        expect(failed.time.completed).toBeDefined()
        const detail = yield* workflows.get(run.id)
        expect(detail.steps.filter((step) => ["pending", "running", "waiting"].includes(step.state))).toEqual([])
        expect(detail.steps.find((step) => step.id === "slow")?.state).toBe("failed")
        expect(yield* workflows.list({ sessionID: session.id, active: true })).toEqual([])
        expect((yield* workflows.list({ sessionID: session.id })).map((item) => item.status)).toEqual(["failed"])

        // Once the database accepts writes again, a retry is not masked by the failure held in memory.
        yield* workflows.retry(run.id)
        expect((yield* settle(workflows, run.id, ["completed", "failed"])).status).toBe("completed")
      }),
    20_000,
  )

  it.live(
    "cancelling a step's session cancels the run",
    () =>
      Effect.gen(function* () {
        const { session } = yield* setup
        const workflows = yield* Workflow.Service
        const run = yield* workflows.start({ sessionID: session.id, workflow: "dynamic", script: CANCELLED_AGENT })
        const detail = yield* workflows.get(run.id).pipe(
          Effect.repeat({
            until: (detail) => detail.steps.some((step) => step.kind === "task" && step.taskID !== undefined),
            schedule: Schedule.spaced("20 millis"),
          }),
          Effect.timeout("10 seconds"),
        )
        const step = detail.steps.find((item) => item.kind === "task")!
        const task = yield* Task.Service.use((tasks) => tasks.get(Task.ID.make(step.taskID!)))
        const sessions = yield* Session.Service
        expect(yield* sessions.interrupt(task.sessionID!)).toBe(true)
        const stopped = yield* settle(workflows, run.id, ["cancelled", "failed", "completed"])
        expect(stopped.status).toBe("cancelled")
        yield* Effect.sleep("200 millis")
        const after = yield* workflows.get(run.id)
        expect(after.steps.find((item) => item.id === step.id)?.state).toBe("cancelled")
        // The script never reached its second agent: the cancelled one did not resolve to null.
        expect(after.steps.filter((item) => item.kind === "task")).toHaveLength(1)
      }),
    20_000,
  )
})
