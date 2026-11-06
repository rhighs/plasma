import { describe, expect } from "bun:test"
import { AIError, ProviderInternalError, RateLimitError } from "@plasma/ai"
import { Agent } from "@plasma/core/agent"
import { Bus } from "@plasma/core/bus"
import { Database } from "@plasma/core/database/database"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Form } from "@plasma/core/form"
import { Job } from "@plasma/core/job"
import { Global } from "@plasma/util/global"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Model } from "@plasma/core/model"
import { Permission } from "@plasma/core/permission"
import { PluginHooks } from "@plasma/core/plugin/hooks"
import { AbsolutePath } from "@plasma/core/schema"
import { Session } from "@plasma/core/session"
import { SessionEvent } from "@plasma/core/session/event"
import { SessionExecution } from "@plasma/core/session/execution"
import { SessionMessage } from "@plasma/core/session/message"
import { SessionRunnerRetry } from "@plasma/core/session/runner/retry"
import { Task } from "@plasma/core/task"
import { TaskRunner } from "@plasma/core/task/runner"
import { TaskWatchdog } from "@plasma/core/task/watchdog"
import { Workflow } from "@plasma/core/workflow"
import { Provider } from "@plasma/schema/provider"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Effect, Schedule } from "effect"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Session.node,
      Task.node,
      Job.node,
      Workflow.node,
      LocationServiceMap.node,
      TaskWatchdog.node,
    ]),
    [SessionExecution.node.replace(SessionExecution.noopLayer), Global.node.replace(tempGlobalLayer), offlineModels],
  ),
)

const setup = Effect.gen(function* () {
  const dir = yield* tmpdirScoped()
  const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
  const sessions = yield* Session.Service
  const parent = yield* sessions.create({ location })
  const child = yield* sessions.create({
    location,
    parentID: parent.id,
    permissions: [{ action: "*", resource: "*", effect: "allow" }],
  })
  const tasks = yield* Task.Service
  const task = yield* tasks.create({ title: "work", parentID: parent.id, sessionID: child.id, running: true })
  return { dir: dir.path, location, sessions, parent, child, tasks, task }
})

const eventually = <A, E, R>(effect: Effect.Effect<A, E, R>, until: (value: A) => boolean) =>
  effect.pipe(Effect.repeat({ until, schedule: Schedule.spaced("10 millis") }), Effect.timeout("3 seconds"))

describe("task stall detection", () => {
  it.live("marks one stall per window and keeps the first attempt", () =>
    Effect.gen(function* () {
      const { tasks, task } = yield* setup
      const watchdog = yield* TaskWatchdog.Service
      const started = task.time.started ?? task.time.updated
      yield* watchdog.sweep(started + 301_000)
      const stalled = yield* tasks.get(task.id)
      expect(stalled.stalled).toBe(true)
      expect(stalled.attempt).toBe(1)

      const updated = stalled.time.updated
      yield* watchdog.sweep(started + 301_000)
      const again = yield* tasks.get(task.id)
      expect(again.time.updated).toBe(updated)
      expect(again.attempt).toBe(1)
    }),
  )

  it.live("does not stall a task waiting on a permission", () =>
    Effect.gen(function* () {
      const { location, child, tasks, task } = yield* setup
      const watchdog = yield* TaskWatchdog.Service
      const locations = yield* LocationServiceMap.Service
      const hooks = yield* PluginHooks.Service.pipe(Effect.provide(locations.get(location)))
      yield* hooks.register("permission", "evaluate", (event) =>
        Effect.sync(() => {
          event.effect = "ask"
        }),
      )
      yield* Permission.Service.use((permission) =>
        permission.ask({ action: "shell", resources: ["touch /tmp/never"], save: [], sessionID: child.id }),
      ).pipe(Effect.provide(locations.get(location)))
      yield* watchdog.sweep((task.time.started ?? task.time.updated) + 301_000)
      expect((yield* tasks.get(task.id)).stalled).toBeUndefined()
    }),
  )

  it.live("does not stall a task waiting on a form", () =>
    Effect.gen(function* () {
      const { location, child, tasks, task } = yield* setup
      const watchdog = yield* TaskWatchdog.Service
      const locations = yield* LocationServiceMap.Service
      yield* Form.Service.use((forms) =>
        forms.create({
          sessionID: child.id,
          title: "Question",
          fields: [{ key: "answer", description: "Answer", type: "string" }],
        }),
      ).pipe(Effect.provide(locations.get(location)))
      yield* watchdog.sweep((task.time.started ?? task.time.updated) + 301_000)
      expect((yield* tasks.get(task.id)).stalled).toBeUndefined()
    }),
  )

  it.live("holds a task on a provider Retry-After and clears the hold on progress", () =>
    Effect.gen(function* () {
      const { child, tasks, task } = yield* setup
      const watchdog = yield* TaskWatchdog.Service
      const bus = yield* Bus.Service
      const messageID = SessionMessage.ID.create()
      yield* bus.publish(SessionEvent.Step.Started, {
        sessionID: child.id,
        assistantMessageID: messageID,
        agent: Agent.ID.make("build"),
        model: Model.Ref.make({ id: Model.ID.make("model"), providerID: Provider.ID.make("test") }),
        started: Date.now(),
      })
      const until = Date.now() + 600_000
      yield* bus.publish(SessionEvent.RetryScheduled, {
        sessionID: child.id,
        assistantMessageID: messageID,
        attempt: 1,
        at: Date.now(),
        error: { type: "rate_limit", message: "slow down", status: 429 },
        waitingUntil: until,
      })
      const held = yield* eventually(tasks.get(task.id), (current) => current.waitingUntil !== undefined)
      expect(held.waitingUntil).toBe(until)
      yield* watchdog.sweep(Date.now() + 301_000)
      expect((yield* tasks.get(task.id)).stalled).toBeUndefined()

      yield* bus.publish(SessionEvent.Text.Delta, {
        sessionID: child.id,
        assistantMessageID: messageID,
        ordinal: 0,
        delta: "working",
      })
      const resumed = yield* eventually(tasks.get(task.id), (current) => current.waitingUntil === undefined)
      expect(resumed.waitingUntil).toBeUndefined()

      // A plain backoff is retry scheduling, not a provider wait.
      yield* bus.publish(SessionEvent.RetryScheduled, {
        sessionID: child.id,
        assistantMessageID: messageID,
        attempt: 2,
        at: Date.now(),
        error: { type: "provider", message: "transient" },
      })
      yield* Effect.sleep("50 millis")
      expect((yield* tasks.get(task.id)).waitingUntil).toBeUndefined()
    }),
  )

  it.live("refuses a restart at the attempt ceiling with a typed reason", () =>
    Effect.gen(function* () {
      const { location, tasks, task } = yield* setup
      yield* tasks.restarted(task.id)
      yield* tasks.restarted(task.id)
      yield* tasks.restarted(task.id)
      yield* tasks.restarted(task.id)
      expect((yield* tasks.get(task.id)).attempt).toBe(5)
      const locations = yield* LocationServiceMap.Service
      const runner = yield* TaskRunner.Service.pipe(Effect.provide(locations.get(location)))
      const error = yield* runner.restart(task.id).pipe(Effect.flip)
      expect(error._tag).toBe("TaskRunner.RestartError")
      expect(error.message).toContain("5 attempts")

      yield* tasks.fail(task.id, { error: "done" })
      const settled = yield* runner.restart(task.id).pipe(Effect.flip)
      expect(settled._tag).toBe("TaskRunner.RestartError")
      expect(settled.message).toContain("already failed")
    }),
  )

  it.live("keeps a restarted task running when its own cancellation settles", () =>
    Effect.gen(function* () {
      const { child, tasks, task } = yield* setup
      yield* tasks.stall(task.id, true)
      yield* tasks.beginRestart(task.id)
      const settled = yield* tasks.settle(child.id, { taskID: task.id, status: "cancelled" })
      expect(settled?.status).toBe("running")
      expect(settled?.stalled).toBe(true)

      const restarted = yield* tasks.restarted(task.id)
      expect(restarted.stalled).toBeUndefined()
      expect(restarted.attempt).toBe(2)
      expect(restarted.status).toBe("running")

      // The guard ends when the new attempt is observed, so later cancellations settle normally.
      yield* tasks.clearRestart(task.id)
      const cancelled = yield* tasks.settle(child.id, { taskID: task.id, status: "cancelled" })
      expect(cancelled?.status).toBe("cancelled")
    }),
  )

  it.live("records that a restart replaced a stalled attempt until a restart that was not a stall", () =>
    Effect.gen(function* () {
      const { tasks, task } = yield* setup
      yield* tasks.stall(task.id, true)
      yield* tasks.restarted(task.id)
      const restarted = yield* tasks.get(task.id)
      expect(restarted.stalled).toBeUndefined()
      expect(restarted.stallRestarted).toBe(true)
      expect(restarted.attempt).toBe(2)

      yield* tasks.restarted(task.id)
      const manual = yield* tasks.get(task.id)
      expect(manual.stallRestarted).toBeUndefined()
      expect(manual.attempt).toBe(3)
    }),
  )

  it.live("settles a cancellation reported without a job start once no restart guard holds", () =>
    Effect.gen(function* () {
      const { parent, child, tasks, task } = yield* setup
      const jobs = yield* Job.Service
      yield* jobs.start({
        id: child.id,
        generation: task.id,
        type: "subagent",
        recovery: {
          kind: "subagent",
          parentSessionID: parent.id,
          childSessionID: child.id,
          agent: "explore",
          description: "work",
          taskID: task.id,
        },
        run: Effect.never,
      })
      expect(yield* jobs.get(child.id)).toMatchObject({ status: "running" })

      // While a restart is in flight the report may come from the attempt it replaced.
      yield* tasks.beginRestart(task.id)
      const guarded = yield* tasks.settle(child.id, { taskID: task.id, status: "cancelled" })
      expect(guarded?.status).toBe("running")

      // Without the guard, a report that cannot name its job start is a real cancellation.
      yield* tasks.clearRestart(task.id)
      const cancelled = yield* tasks.settle(child.id, { taskID: task.id, status: "cancelled" })
      expect(cancelled?.status).toBe("cancelled")
      yield* jobs.cancel(child.id)
    }),
  )

  it.live("ignores a cancellation reported by an attempt older than the current job", () =>
    Effect.gen(function* () {
      const { parent, child, tasks, task } = yield* setup
      const jobs = yield* Job.Service
      const job = yield* jobs.start({
        id: child.id,
        generation: task.id,
        type: "subagent",
        recovery: {
          kind: "subagent",
          parentSessionID: parent.id,
          childSessionID: child.id,
          agent: "explore",
          description: "work",
          taskID: task.id,
        },
        run: Effect.never,
      })
      const stale = yield* tasks.settle(child.id, {
        taskID: task.id,
        status: "cancelled",
        jobStarted: job.started_at - 1,
      })
      expect(stale?.status).toBe("running")
      yield* jobs.cancel(child.id)
    }),
  )
})

describe("provider retry waits", () => {
  const decide = (cause: AIError) =>
    Effect.gen(function* () {
      const policy = yield* SessionRunnerRetry.policy(Session.ID.make("ses_retry"))
      return yield* policy({
        cause,
        error: { type: "provider", message: cause.message },
        agent: Agent.ID.make("build"),
        model: Model.Ref.make({ id: Model.ID.make("model"), providerID: Provider.ID.make("test") }),
        hook: () => Effect.void,
        retry: true,
      })
    })

  it.live("marks a Retry-After retry as a provider wait", () =>
    Effect.gen(function* () {
      const decision = yield* decide(
        new AIError({ reason: new RateLimitError({ message: "slow down", retryAfterMs: 60_000 }) }),
      )
      expect(decision).toMatchObject({ retry: true, providerWait: true })
      if (decision.retry !== true) throw new Error("expected a retry")
      expect(decision.delay).toBeGreaterThanOrEqual(60_000)
    }),
  )

  it.live("does not mark an ordinary backoff as a provider wait", () =>
    Effect.gen(function* () {
      const decision = yield* decide(new AIError({ reason: new ProviderInternalError({ message: "transient" }) }))
      expect(decision.retry).toBe(true)
      expect(decision).not.toHaveProperty("providerWait")
      if (decision.retry !== true) throw new Error("expected a retry")
      expect(decision.delay).toBeLessThan(60_000)
    }),
  )
})
