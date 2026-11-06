export * as TaskWatchdog from "./watchdog.js"

import { SessionEvent } from "@plasma/schema/session-event"
import { makeGlobalNode, Node } from "@plasma/util/effect/app-node"
import type { LayerNode } from "@plasma/util/effect/layer-node"
import { Cause, Context, Effect, Exit, Layer, Schedule, Stream } from "effect"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { Form } from "../form.js"
import { LocationServiceMap } from "../location-service-map.js"
import { Permission } from "../permission.js"
import { Session } from "../session.js"
import { Task } from "../task.js"
import { Workflow } from "../workflow.js"
import { TaskProgress } from "./progress.js"
import { TaskRunner } from "./runner.js"

export const DEFAULT_STALL_SECONDS = 300
const SWEEP_INTERVAL = "30 seconds"

/**
 * A task is stalled when its child Session has produced no observed progress for the stall window and is not
 * legitimately waiting on a person or a provider. Worktree-isolated tasks are restarted automatically; a task
 * that shares the working tree is only marked, so its writes cannot run twice.
 */
export interface Interface {
  /** Evaluates every running task once. Tests pass the clock they want; production runs it on a timer. */
  readonly sweep: (now?: number) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@plasma/TaskWatchdog") {}

// A restart guard ends when the new attempt starts work, not when the old attempt's cancellation is observed.
const Resumed = new Set<string>([SessionEvent.Execution.Started.type, SessionEvent.Step.Started.type])

const alive = (task: Task.Info) => task.status === "running" || task.status === "waiting"

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const tasks = yield* Task.Service
    const sessions = yield* Session.Service
    const bus = yield* Bus.Service
    const workflows = yield* Workflow.Service
    const locations = yield* LocationServiceMap.Service
    // Last observed child activity by Session; a running task whose Session has no entry falls back to its row.
    const activity = new Map<string, number>()
    // Running tasks by child Session, kept fresh from task.updated so event handlers stay query-free.
    const tracked = new Map<string, Task.Info>()

    const remember = (task: Task.Info) => {
      if (!task.sessionID) return
      if (alive(task)) tracked.set(task.sessionID, task)
      else if (tracked.get(task.sessionID)?.id === task.id) tracked.delete(task.sessionID)
    }

    const refresh = Effect.fnUntraced(function* () {
      const running = (yield* tasks.list({ finished: false })).filter(alive)
      tracked.clear()
      for (const task of running) if (task.sessionID) tracked.set(task.sessionID, task)
      return running
    })

    const settings = (session: Session.Info) =>
      Effect.gen(function* () {
        const entries = yield* Config.Service.use((config) => config.entries()).pipe(
          Effect.provide(locations.get(session.location)),
        )
        return { seconds: Math.max(1, Config.latest(entries, "workflow")?.stall_seconds ?? DEFAULT_STALL_SECONDS) }
      })

    const blocked = (session: Session.Info) =>
      Effect.gen(function* () {
        const permission = yield* Permission.Service
        const forms = yield* Form.Service
        return (
          (yield* permission.forSession(session.id)).length > 0 ||
          (yield* forms.list({ sessionID: session.id })).length > 0
        )
      }).pipe(
        Effect.provide(locations.get(session.location)),
        Effect.orElseSucceed(() => true),
      )

    const restart = Effect.fnUntraced(function* (task: Task.Info, session: Session.Info) {
      const restarted = task.workflow
        ? workflows.restartTask(task.id, "stalled")
        : TaskRunner.Service.use((runner) => runner.restart(task.id)).pipe(
            Effect.provide(locations.get(session.location)),
          )
      const exit = yield* restarted.pipe(Effect.exit)
      if (Exit.isFailure(exit) && !Cause.hasInterruptsOnly(exit.cause))
        yield* Effect.logDebug("task restart after a stall was refused", { task: task.id })
    })

    const check = Effect.fnUntraced(function* (task: Task.Info, now: number) {
      // One mark per window: progress clears it, and a restart consumes the window so the next sweep waits again.
      if (task.stalled) return
      if (task.waitingUntil !== undefined && task.waitingUntil > now) return
      const child = yield* sessions.get(task.sessionID!).pipe(Effect.option)
      if (child._tag === "None") return
      const parent = yield* sessions.get(task.parentID).pipe(Effect.option)
      if (parent._tag === "None") return
      const cfg = yield* settings(parent.value).pipe(Effect.orElseSucceed(() => ({ seconds: DEFAULT_STALL_SECONDS })))
      const since = activity.get(child.value.id) ?? task.time.started ?? task.time.updated
      if (now - since < cfg.seconds * 1000) return
      if (yield* blocked(child.value)) return
      yield* tasks.stall(task.id, true).pipe(Effect.ignore)
      activity.set(child.value.id, now)
      if (task.isolation !== "worktree" || !task.worktree) return
      yield* restart(task, parent.value)
    })

    yield* bus.subscribe(Task.Event.Updated).pipe(
      Stream.runForEach((event) => Effect.sync(() => remember(event.data.task))),
      Effect.catchCause((cause) => Effect.logWarning("task watchdog tracking stopped", cause)),
      Effect.forkScoped({ startImmediately: true }),
    )

    yield* bus.subscribe(TaskProgress.events).pipe(
      Stream.runForEach((event) =>
        Effect.gen(function* () {
          activity.set(event.data.sessionID, event.created ?? Date.now())
          const task = tracked.get(event.data.sessionID)
          if (!task) return
          // A new attempt is now observed, so its own cancellations may settle it again.
          if (Resumed.has(event.type)) yield* tasks.clearRestart(task.id)
          if (task.waitingUntil !== undefined) yield* tasks.hold(task.id, undefined).pipe(Effect.ignore)
          if (task.stalled) yield* tasks.stall(task.id, false).pipe(Effect.ignore)
        }),
      ),
      Effect.catchCause((cause) => Effect.logWarning("task watchdog progress tracking stopped", cause)),
      Effect.forkScoped({ startImmediately: true }),
    )

    yield* bus.subscribe(SessionEvent.RetryScheduled).pipe(
      Stream.runForEach((event) =>
        Effect.gen(function* () {
          const task =
            tracked.get(event.data.sessionID) ??
            (yield* tasks.list({ sessionID: event.data.sessionID, finished: false })).find(alive)
          if (!task) return
          if (task.sessionID && !tracked.has(task.sessionID)) tracked.set(task.sessionID, task)
          if (event.data.waitingUntil !== undefined)
            yield* tasks.hold(task.id, event.data.waitingUntil).pipe(Effect.ignore)
          else if (task.waitingUntil !== undefined) yield* tasks.hold(task.id, undefined).pipe(Effect.ignore)
        }),
      ),
      Effect.catchCause((cause) => Effect.logWarning("task watchdog retry tracking stopped", cause)),
      Effect.forkScoped({ startImmediately: true }),
    )

    const sweep: Interface["sweep"] = Effect.fn("TaskWatchdog.sweep")(function* (now) {
      const at = now ?? Date.now()
      const running = yield* refresh()
      yield* Effect.forEach(running, (task) => check(task, at), { discard: true })
    })

    yield* sweep().pipe(
      Effect.catchCause((cause) => Effect.logWarning("task watchdog sweep failed", cause)),
      Effect.repeat(Schedule.spaced(SWEEP_INTERVAL)),
      Effect.forkScoped({ startImmediately: true }),
    )

    return Service.of({ sweep })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Task.node, Session.node, Bus.node, Workflow.node, LocationServiceMap.node],
})
