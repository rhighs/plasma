export * as SubagentJob from "./subagent-job.js"

import { KeyedMutex } from "../effect/keyed-mutex.js"

import { DateTime, Deferred, Duration, Effect, Exit, Option, Schema, Scope, Stream } from "effect"
import { Agent } from "../agent.js"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { Form } from "../form.js"
import { Job } from "../job.js"
import { Permission } from "../permission.js"
import { Session } from "../session.js"
import { SessionEvent } from "./event.js"
import { SessionMessage } from "./message.js"
import { SessionSchema } from "./schema.js"
import { SubagentCompletion } from "./subagent-completion.js"
import { Task } from "../task.js"

type Recovery = Extract<Job.Recovery, { kind: "subagent" }>

/** Wall-clock limit for one subagent run unless the agent or `experimental.subagent_timeout` sets one. */
export const DEFAULT_TIMEOUT = 60 * 60 * 1000

export const State = Schema.Literals([
  "queued",
  "running",
  "waiting_permission",
  "completed",
  "failed",
  "cancelled",
  "timed_out",
])
export type State = typeof State.Type

export class StartConflict extends Schema.TaggedError<StartConflict>()("SubagentJob.StartConflict", {
  sessionID: SessionSchema.ID,
}) {}

const ownership = KeyedMutex.makeUnsafe<SessionSchema.ID>()
const owned = <A, E, R>(sessionID: SessionSchema.ID, effect: Effect.Effect<A, E, R>) =>
  ownership.withLock(sessionID)(effect)

/**
 * A subagent task's state. A finished job decides it. While the job runs, or when no job observes
 * the child, the child's execution decides it, and a pending permission ask or form marks it waiting.
 */
export function state(input: {
  readonly job?: Pick<Job.Info, "status">
  readonly active: boolean
  readonly waiting: boolean
  readonly outcome?: SessionSchema.Info["outcome"]
}): State {
  if (input.job !== undefined && input.job.status !== "running")
    return input.job.status === "error" ? "failed" : input.job.status
  if (input.active) return input.waiting ? "waiting_permission" : "running"
  if (input.job !== undefined || input.outcome === undefined) return "queued"
  if (input.outcome === "succeeded") return "completed"
  if (input.outcome === "failed") return "failed"
  return "cancelled"
}

/** A child's current task state, read from its Location's permission and form services. */
export const status = Effect.fn("SubagentJob.status")(function* (sessionID: SessionSchema.ID) {
  const jobs = yield* Job.Service
  const sessions = yield* Session.Service
  const permission = yield* Permission.Service
  const forms = yield* Form.Service
  return state({
    job: yield* jobs.get(sessionID),
    active: (yield* sessions.active).has(sessionID),
    waiting: (yield* permission.forSession(sessionID)).length > 0 || (yield* forms.list({ sessionID })).length > 0,
    outcome: Option.getOrUndefined(yield* sessions.get(sessionID).pipe(Effect.option))?.outcome,
  })
})

interface Runner {
  owned: typeof owned
  cancelOwned: (sessionID: SessionSchema.ID, taskID?: Task.ID) => Effect.Effect<State>
  /** Runs `admit` (the child's prompt admission) and starts or joins the job observing the child. */
  start: <E = never>(
    recovery: Recovery,
    admit?: Effect.Effect<unknown, E>,
    recoverable?: boolean,
  ) => Effect.Effect<Job.Info, E | StartConflict>
  background: (recovery: Recovery) => Effect.Effect<void>
  notify: (recovery: Recovery, generation: string) => Effect.Effect<void>
  /**
   * Ends the child's task as cancelled and interrupts its execution. A background task's parent
   * receives the cancellation notice; a finished task keeps its terminal state.
   */
  cancel: (sessionID: SessionSchema.ID, taskID?: Task.ID) => Effect.Effect<State>
  /**
   * Reports child busy periods no subagent job observed: turns prompted directly by a user or
   * plugin, turns woken by the child's own background work, and turns that started while the
   * observing job was already settling. Fork once per Location.
   */
  observe: Effect.Effect<void>
}

export const make: Effect.Effect<
  Runner,
  never,
  Session.Service | Job.Service | Agent.Service | Config.Service | Bus.Service | Task.Service | Scope.Scope
> = Effect.gen(function* () {
  const sessions = yield* Session.Service
  const tasks = yield* Task.Service
  const jobs = yield* Job.Service
  const agents = yield* Agent.Service
  const config = yield* Config.Service
  const bus = yield* Bus.Service
  const scope = yield* Scope.Scope
  // One observer per job generation, including continuations of the same child.
  const notifications = new Set<string>()
  // Children whose prompt admission is in flight; the busy period it starts belongs to the job it starts.
  const launching = new Map<SessionSchema.ID, number>()
  // Start time of each busy period in flight at this Location, keyed by Session.
  const busy = new Map<SessionSchema.ID, number>()

  const notify = Effect.fn("SubagentJob.notify")(function* (recovery: Recovery, generation: string) {
    const key = `${recovery.childSessionID}:${generation}`
    if (notifications.has(key)) return
    notifications.add(key)
    yield* Effect.gen(function* () {
      const info = (yield* jobs.wait({ id: recovery.childSessionID })).info
      if (info) yield* SubagentCompletion.deliver(sessions, jobs, tasks, { ...info, recovery })
    }).pipe(
      Effect.ensuring(Effect.sync(() => notifications.delete(key))),
      Effect.forkIn(scope, { startImmediately: true }),
    )
  })

  const background = Effect.fn("SubagentJob.background")(function* (recovery: Recovery) {
    const info = yield* jobs.background(recovery.childSessionID)
    if (info) yield* notify(recovery, info.generation ?? info.notificationID ?? recovery.childSessionID)
  })

  const recent = (sessionID: SessionSchema.ID) => sessions.messages({ sessionID, order: "desc", limit: 20 })

  // Waits until the child is idle and reports its last busy period. `since` marks the first
  // busy period this job covers; an assistant message older than it is a result already reported.
  const settled = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, since = 0) {
    yield* sessions.wait(sessionID)
    const outcome = (yield* sessions.get(sessionID)).outcome
    if (outcome === "interrupted") return yield* Effect.interrupt
    const messages = yield* recent(sessionID)
    if (outcome === "failed") {
      const failed = messages.find((message) => message.type === "assistant")
      return yield* Effect.fail(
        new Error(failed?.type === "assistant" && failed.error ? failed.error.message : "Subagent failed"),
      )
    }
    const assistant = completed(messages)
    if (assistant === undefined || DateTime.toEpochMillis(assistant.time.created) < since)
      return SubagentCompletion.NO_NEW_RESULT
    return SubagentCompletion.text(assistant)
  })

  // The child's agent decides its wall-clock limit, falling back to the configured default.
  const child = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
    const session = Option.getOrUndefined(yield* sessions.get(sessionID).pipe(Effect.option))
    const agent = session?.agent === undefined ? undefined : yield* agents.get(session.agent)
    const timeout =
      agent?.timeout ?? Config.latest(yield* config.entries(), "experimental")?.subagent_timeout ?? DEFAULT_TIMEOUT
    return { session, agent, timeout }
  })

  const start = <E = never>(recovery: Recovery, admit: Effect.Effect<unknown, E> = Effect.void, recoverable = false) =>
    Effect.gen(function* () {
      const sessionID = recovery.childSessionID
      const bounded = { ...recovery, timeout: recovery.timeout ?? (yield* child(sessionID)).timeout }
      const ready = recoverable ? yield* Deferred.make<void>() : undefined
      const generation = recovery.taskID ?? SessionMessage.ID.create()
      launching.set(sessionID, (launching.get(sessionID) ?? 0) + 1)
      const run = ready
        ? Deferred.await(ready).pipe(Effect.andThen(bound(settled(sessionID), bounded, { jobs, sessions, scope })))
        : bound(
            Effect.gen(function* () {
              const exit = yield* Effect.exit(sessions.resume(sessionID))
              // A doorbell rung while the joined execution settled (a continuation admitted in
              // that window, or the child's own background work) starts a successor before
              // `resume` returns. Follow it so the result covers the admitted work.
              if ((yield* sessions.active).has(sessionID)) return yield* settled(sessionID)
              if (Exit.isFailure(exit)) return yield* Effect.failCause(exit.cause)
              return SubagentCompletion.text(completed(yield* recent(sessionID)))
            }),
            bounded,
            { jobs, sessions, scope },
          )
      const begin = jobs.start({
        id: sessionID,
        generation,
        type: "subagent",
        title: recovery.description,
        metadata: {},
        recovery: bounded,
        // Guarded admission already wakes execution; forcing a run here could start a second call
        // if that execution finished before this observer was scheduled. Its time limit starts only
        // after admission succeeds, so a slow permission or hook cannot orphan later execution.
        run,
      })
      const launch = ready
        ? Effect.acquireUseRelease(
            begin,
            (info) =>
              Effect.uninterruptibleMask((restore) =>
                Effect.gen(function* () {
                  if (info.recovery?.kind !== "subagent" || info.recovery.taskID !== recovery.taskID)
                    return yield* new StartConflict({ sessionID })
                  yield* jobs.background(sessionID)
                  yield* restore(admit)
                  yield* Deferred.succeed(ready, undefined)
                  yield* notify(recovery, generation)
                  return info
                }),
              ),
            (info, exit) =>
              Effect.gen(function* () {
                if (
                  Exit.isSuccess(exit) ||
                  info.recovery?.kind !== "subagent" ||
                  info.recovery.taskID !== recovery.taskID
                )
                  return
                const cancelled = yield* jobs.cancel(sessionID, { generation })
                const current = yield* sessions.get(sessionID).pipe(Effect.option)
                const intent = current._tag === "Some" ? current.value.resume : undefined
                if (intent?.taskID === recovery.taskID)
                  yield* sessions.interrupt(sessionID, { awaitSettlement: true }).pipe(Effect.orDie)
                if (cancelled?.notificationID) yield* jobs.completeBackground(cancelled.notificationID)
              }),
          )
        : admit.pipe(Effect.andThen(begin))
      return yield* launch.pipe(
        Effect.ensuring(
          Effect.sync(() => {
            const count = launching.get(sessionID) ?? 0
            if (count <= 1) launching.delete(sessionID)
            else launching.set(sessionID, count - 1)
          }),
        ),
      )
    })

  const recoveryOf = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
    const found = yield* child(sessionID)
    if (found.session?.parentID === undefined) return undefined
    return {
      kind: "subagent" as const,
      parentSessionID: found.session.parentID,
      childSessionID: sessionID,
      taskID: null,
      agent: found.agent?.name ?? found.session.agent ?? "subagent",
      description: found.session.title ?? "subagent",
      timeout: found.timeout,
    }
  })

  // A busy period that starts while no job observes the child gets its own background job, so
  // its outcome is durably reported like any background subagent, including across restarts.
  const adopt = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, since: number) {
    if (launching.has(sessionID) || (yield* jobs.get(sessionID))?.status === "running") return
    const recovery = yield* recoveryOf(sessionID)
    if (recovery === undefined) return
    const notificationID = SessionMessage.ID.create()
    const info = yield* jobs.start({
      id: sessionID,
      type: "subagent",
      title: recovery.description,
      metadata: {},
      recovery,
      notificationID,
      generation: notificationID,
      run: bound(settled(sessionID, since), recovery, { jobs, sessions, scope }),
    })
    // Another start won the race; its owner observes and reports this busy period.
    if (info.notificationID !== notificationID) return
    yield* background(recovery)
  })

  // Backstop for a busy period that started while the previous job was already settling: that job
  // skipped adoption by still running, then completed before the busy period ended.
  const report = Effect.fnUntraced(function* (
    event:
      | typeof SessionEvent.Execution.Succeeded.Type
      | typeof SessionEvent.Execution.Failed.Type
      | typeof SessionEvent.Execution.Interrupted.Type,
    since: number,
  ) {
    const sessionID = event.data.sessionID
    const job = yield* jobs.get(sessionID)
    if (job !== undefined && covers(job, since, event.created)) return
    const recovery = yield* recoveryOf(sessionID)
    if (recovery === undefined) return
    if (event.type === SessionEvent.Execution.Failed.type)
      return yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
        status: "error",
        error: event.data.error.message,
        recovery,
        ...(job ? { started_at: job.started_at } : {}),
      })
    if (event.type === SessionEvent.Execution.Interrupted.type)
      return yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
        status: "cancelled",
        recovery,
        ...(job ? { started_at: job.started_at } : {}),
      })
    const assistant = completed(yield* recent(sessionID))
    if (assistant === undefined || DateTime.toEpochMillis(assistant.time.created) < since) return
    yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
      status: "completed",
      output: SubagentCompletion.text(assistant),
      recovery,
      ...(job ? { started_at: job.started_at } : {}),
    })
  })

  const observe = bus
    .subscribe([
      SessionEvent.Execution.Started,
      SessionEvent.Execution.Succeeded,
      SessionEvent.Execution.Failed,
      SessionEvent.Execution.Interrupted,
    ])
    .pipe(
      Stream.runForEach((event) => {
        const sessionID = event.data.sessionID
        if (event.type === SessionEvent.Execution.Started.type) {
          busy.set(sessionID, event.created)
          return adopt(sessionID, event.created).pipe(Effect.catchCause((cause) => logFailure(sessionID, cause)))
        }
        const since = busy.get(sessionID) ?? 0
        busy.delete(sessionID)
        // Shutdown keeps the execution claim; restart recovery owns what happens next.
        if (event.type === SessionEvent.Execution.Interrupted.type && event.data.reason === "shutdown")
          return Effect.void
        return report(event, since).pipe(Effect.catchCause((cause) => logFailure(sessionID, cause)))
      }),
      Effect.forkIn(scope, { startImmediately: true }),
      Effect.asVoid,
    )

  // The job settles as cancelled before the interruption lands, so the child's own settlement
  // cannot race it into another outcome and the busy period stays covered by the cancelled job.
  const cancel = Effect.fn("SubagentJob.cancel")(function* (sessionID: SessionSchema.ID, taskID?: Task.ID) {
    const job = yield* jobs.cancel(sessionID, taskID === undefined ? undefined : { generation: taskID })
    if (taskID !== undefined && job === undefined) return "cancelled" as const
    // A subsequent explicit resume must see the terminal child, not its interruption cleanup.
    const interrupted = yield* sessions.interrupt(sessionID, { awaitSettlement: true }).pipe(Effect.orDie)
    if (job?.status === "cancelled" && job.recovery?.kind === "subagent" && job.recovery.taskID !== null)
      yield* tasks.settle(sessionID, {
        status: "cancelled",
        error: "Cancelled",
        ...(job.recovery.taskID ? { taskID: Task.ID.make(job.recovery.taskID) } : {}),
        jobStarted: job.started_at,
      })
    if (job === undefined && interrupted) return "cancelled" as const
    const outcome = Option.getOrUndefined(yield* sessions.get(sessionID).pipe(Effect.option))?.outcome
    return state({ job, active: false, waiting: false, outcome })
  })

  return {
    start,
    background,
    notify,
    cancelOwned: cancel,
    cancel: (sessionID, taskID) => owned(sessionID, cancel(sessionID, taskID)),
    owned,
    observe,
  }
})

/**
 * Bounds a subagent run by the wall-clock limit its recovery records. The run fails first, so its job
 * settles as timed out before the child is interrupted; that interruption then cannot turn the outcome
 * into a cancellation.
 */
export function bound<E>(
  run: Effect.Effect<string, E>,
  recovery: Recovery,
  services: {
    readonly jobs: Pick<Job.Interface, "wait">
    readonly sessions: Pick<Session.Interface, "interrupt">
    readonly scope: Scope.Scope
  },
): Effect.Effect<string, E | Job.TimeoutError> {
  const timeout = recovery.timeout
  if (!timeout) return run
  return run.pipe(
    Effect.timeoutOrElse({
      duration: Duration.millis(timeout),
      orElse: () =>
        services.jobs.wait({ id: recovery.childSessionID }).pipe(
          Effect.andThen(services.sessions.interrupt(recovery.childSessionID).pipe(Effect.orDie)),
          Effect.forkIn(services.scope),
          Effect.andThen(
            Effect.fail(
              new Job.TimeoutError({
                message: `Exceeded the time limit of ${Duration.format(Duration.millis(timeout))}`,
              }),
            ),
          ),
        ),
    }),
  )
}

function completed(messages: readonly SessionMessage.Info[]) {
  return messages.find(
    (message): message is SessionMessage.Assistant =>
      message.type === "assistant" && message.time.completed !== undefined && message.error === undefined,
  )
}

// Jobs settle only after the busy period they observe has ended, so a job covers a busy period
// that ended no later than it completed. A job cancelled or timed out while the busy period ran
// abandoned it deliberately, and its own outcome already told the parent.
function covers(job: Job.Info, since: number, ended: number) {
  if (job.status === "running") return true
  const completed = job.completed_at ?? 0
  return job.status === "cancelled" || job.status === "timed_out" ? completed >= since : completed >= ended
}

const logFailure = (sessionID: SessionSchema.ID, cause: unknown) =>
  Effect.logError("Failed to observe subagent busy period", cause).pipe(Effect.annotateLogs({ sessionID }))
