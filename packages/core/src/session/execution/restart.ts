export * as SessionRestart from "./restart.js"

import { Cause, Context, Effect, Layer } from "effect"
import { and, eq, isNotNull } from "drizzle-orm"
import { SessionTable } from "../sql.js"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Bus } from "../../bus.js"
import { Job } from "../../job.js"
import { Session } from "../../session.js"
import { SessionEvent } from "../event.js"
import { SessionExecution } from "../execution.js"
import type { Reservation } from "../run-coordinator.js"
import { SessionSchema } from "../schema.js"
import { SessionStore } from "../store.js"
import { ShellResult } from "../../shell/result.js"
import { SubagentCompletion } from "../subagent-completion.js"
import { SubagentJob } from "../subagent-job.js"
import { Task } from "../../task.js"
import { Database } from "../../database/database.js"
import { WorkflowStore } from "../../workflow/store.js"

// Permission and question waits are process-local and never survive a restart. Shutdown settles them
// for clients and records the call as aborted ("Interaction cancelled because the location shut down";
// after a crash, "Tool execution interrupted"), so the resumed turn sees the failed call and asks
// again under a new request ID. Clients drop the old prompt when they re-fetch pending requests on
// reconnect.
const CONTINUE_AFTER_SERVER_RESTART =
  "The server restarted while you were working. Continue from where you left off without repeating completed work."

const RESUME_EXHAUSTED = {
  type: "aborted",
  message: "Execution was interrupted repeatedly and will not be resumed automatically.",
} as const

export interface Options {
  /**
   * Times a single turn may be resumed before it is terminalized instead.
   * The counter is durable and only a terminal event resets it, so a turn
   * that keeps dying cannot crash-loop across restarts. Turns that complete
   * never accumulate: the budget is per-turn, not per-session.
   */
  readonly maxAttempts?: number
}

const DEFAULT_MAX_ATTEMPTS = 10

class ResumeClaimLost extends Error {}

export interface Interface {
  /**
   * Resumes Sessions whose execution claim was never released — turns orphaned
   * by a process that died without teardown, or interrupted by a graceful
   * shutdown (which preserves the claim on purpose). The claim is never
   * cleared here: only a terminal event releases it, so a death anywhere in
   * the resume path leaves the same orphaned claim for the next boot.
   */
  readonly resumeSuspendedSessions: Effect.Effect<void>
  /**
   * The session half of the boot sweep, safe to repeat while the process stays
   * up: claims not active in this process are reserved and resumed. A turn can
   * be orphaned without a restart — a killed drain, a released location — and
   * without this sweep it would sit dead until the next boot.
   */
  readonly sweepOrphanedSessions: Effect.Effect<void>
}

/**
 * Recovery for orphaned executions. Claims are written at turn start by
 * SessionExecution, so this sweep needs no cooperation from the previous
 * process: crash, SIGKILL, isolate eviction, and graceful restart all leave
 * the same durable signature.
 *
 * Recovery is at-least-once: local coordination prevents concurrent drains,
 * not repeated external side effects after a crash.
 *
 * The sweep assumes every orphaned claim's owner is dead. The managed-server
 * protocol guarantees this: a successor is only spawned after the previous
 * process is confirmed dead (client service `kill`/`evict` poll the PID), the
 * registration lock admits one managed server at a time, and unregistered
 * servers sharing the database never sweep. The service is inert until called
 * — the managed server invokes it at boot; embedders may call it from their
 * own start-up.
 */
export class Service extends Context.Service<Service, Interface>()("@supercode/SessionRestart") {}

export const layer = (options?: Options) =>
  Layer.effect(
    Service,
    Effect.gen(function* () {
      const store = yield* SessionStore.Service
      const execution = yield* SessionExecution.Service
      const bus = yield* Bus.Service
      const jobs = yield* Job.Service
      const sessions = yield* Session.Service
      const tasks = yield* Task.Service
      const { db } = yield* Database.Service
      const scope = yield* Effect.scope
      const maxAttempts = options?.maxAttempts ?? DEFAULT_MAX_ATTEMPTS

      const prepareResume = Effect.fnUntraced(function* (
        sessionID: SessionSchema.ID,
        owned: Effect.Effect<boolean> = Effect.succeed(true),
      ) {
        const current = yield* db
          .select({
            claimed: SessionTable.time_suspended,
            attempts: SessionTable.resume_attempts,
          })
          .from(SessionTable)
          .where(eq(SessionTable.id, sessionID))
          .get()
          .pipe(Effect.orDie)
        if (!current || current.claimed === null) return false
        const claim = current.claimed
        const attempts = current.attempts + 1
        const commit = (exhausted: boolean) => () =>
          Effect.gen(function* () {
            if (!(yield* owned)) return yield* Effect.die(new ResumeClaimLost())
            const row = yield* db
              .update(SessionTable)
              .set(
                exhausted
                  ? {
                      time_suspended: null,
                      resume_attempts: 0,
                    }
                  : {
                      resume_attempts: attempts,
                    },
              )
              .where(
                and(
                  eq(SessionTable.id, sessionID),
                  eq(SessionTable.time_suspended, claim),
                  eq(SessionTable.resume_attempts, current.attempts),
                ),
              )
              .returning({ id: SessionTable.id })
              .get()
              .pipe(Effect.orDie)
            if (!row) return yield* Effect.die(new ResumeClaimLost())
          })
        const publish = <A>(effect: Effect.Effect<A>) =>
          effect.pipe(
            Effect.as(true),
            Effect.catchCause((cause) =>
              Cause.squash(cause) instanceof ResumeClaimLost ? Effect.succeed(false) : Effect.failCause(cause),
            ),
          )
        if (attempts > maxAttempts) {
          yield* publish(
            bus.publish(
              SessionEvent.Execution.Failed,
              { sessionID, error: RESUME_EXHAUSTED },
              { commit: commit(true) },
            ),
          )
          return false
        }
        return yield* publish(
          bus.publish(
            SessionEvent.Synthetic,
            {
              sessionID,
              text: CONTINUE_AFTER_SERVER_RESTART,
              description: "Continuing after restart",
              metadata: { notice: "restart" },
            },
            { commit: commit(false) },
          ),
        )
      })

      const recoverShell = Effect.fnUntraced(function* (
        background: Job.Background,
        recovery: Extract<Job.Recovery, { kind: "shell" }>,
      ) {
        const state = background.status === "running" ? "cancelled" : background.status
        const text =
          background.status === "running"
            ? "Command cancelled because the server restarted"
            : state === "completed"
              ? (background.output ?? "Command completed")
              : state === "error"
                ? (background.error ?? "Command failed")
                : "Command cancelled"

        yield* sessions
          .synthetic({
            id: background.notificationID,
            sessionID: recovery.sessionID,
            description: recovery.command,
            ...ShellResult.notification({
              jobID: background.id,
              shellID: recovery.shellID,
              command: recovery.command,
              state,
              text,
            }),
            // Restart notices must not revive idle owners of long-lived shells.
            // Interrupted executions resume separately after their notices are admitted.
            resume: false,
          })
          .pipe(
            Effect.catchTag("Session.NotFoundError", () => Effect.void),
            Effect.orDie,
          )
        yield* jobs.completeBackground(background.notificationID)
      })

      const recoverSubagent = Effect.fnUntraced(function* (
        background: Job.Background,
        recovery: Extract<Job.Recovery, { kind: "subagent" }>,
        reservations: ReadonlyMap<SessionSchema.ID, Reservation>,
      ) {
        const child = yield* store.get(recovery.childSessionID)
        const parent = yield* store.get(recovery.parentSessionID)
        if (!child || child.parentID !== recovery.parentSessionID || !parent)
          return {
            parentID: parent?.id,
            deliver: Effect.gen(function* () {
              if (recovery.taskID)
                yield* tasks
                  .fail(Task.ID.make(recovery.taskID), { error: "Subagent session or parent no longer exists" })
                  .pipe(Effect.ignore)
              yield* jobs.completeBackground(background.notificationID)
            }),
          }

        const notify = Effect.fnUntraced(function* (
          result: Pick<Job.Background, "status" | "output" | "error">,
          resume: false | Effect.Effect<boolean> | undefined,
        ) {
          yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
            ...result,
            recovery,
            notificationID: background.notificationID,
            resume,
          }).pipe(Effect.orDie)
        })
        const notification = (
          result: Pick<Job.Background, "status" | "output" | "error">,
          resume: false | Effect.Effect<boolean> | undefined = reservations.has(recovery.parentSessionID)
            ? false
            : undefined,
        ) => ({
          parentID: recovery.parentSessionID,
          deliver: notify(result, resume),
        })

        if (background.status !== "running") {
          return notification(background)
        }
        if (recovery.resume) {
          const intent = child.resume
          if (intent?.taskID !== recovery.taskID || intent?.requesterID !== recovery.parentSessionID)
            return notification({ status: "error", error: "Resume admission did not complete before restart" })
        }
        if (recovery.resume) {
          const claim = yield* db
            .select({ claimed: SessionTable.time_suspended })
            .from(SessionTable)
            .where(eq(SessionTable.id, child.id))
            .get()
            .pipe(Effect.orDie)
          // A terminal projection releases the claim even when its idle timestamp shares the
          // admission millisecond. Shutdown advances idle but deliberately retains the claim.
          if (claim?.claimed === null) {
            const messages = yield* store.context(child.id).pipe(Effect.orDie)
            const assistant = messages.findLast((message) => message.type === "assistant")
            return notification(
              child.outcome === "succeeded"
                ? { status: "completed", output: SubagentCompletion.text(assistant) }
                : child.outcome === "failed"
                  ? {
                      status: "error",
                      error:
                        assistant?.type === "assistant"
                          ? (assistant.error?.message ?? "Subagent failed")
                          : "Subagent failed",
                    }
                  : { status: "cancelled" },
            )
          }
        }
        if (yield* execution.isActive(recovery.childSessionID)) return
        if (
          !(yield* prepareResume(
            recovery.childSessionID,
            execution.isActive(recovery.childSessionID).pipe(Effect.map((active) => !active)),
          ))
        ) {
          return notification({ status: "error", error: RESUME_EXHAUSTED.message })
        }

        yield* jobs.start({
          id: background.id,
          generation: recovery.taskID ?? background.notificationID,
          type: "subagent",
          title: recovery.description,
          notificationID: background.notificationID,
          recovery,
          run: SubagentJob.bound(
            execution.resume(recovery.childSessionID).pipe(
              Effect.andThen(store.context(recovery.childSessionID)),
              Effect.map((messages) => {
                const assistant = messages.findLast(
                  (message) =>
                    message.type === "assistant" && message.time.completed !== undefined && message.error === undefined,
                )
                return SubagentCompletion.text(assistant)
              }),
            ),
            recovery,
            { jobs, sessions, scope },
          ),
        })
        yield* jobs.background(background.id)
        yield* jobs.wait({ id: background.id }).pipe(
          Effect.flatMap((result) => {
            if (!result.info) return Effect.void
            return notification(result.info, reservations.get(recovery.parentSessionID)?.wake).deliver
          }),
          Effect.forkIn(scope),
        )
      })

      // The boot sweep can only run once, but a turn can be orphaned while this process
      // stays up. Reserve every claim this process does not own and resume it, exactly as
      // boot would; a claim that is being drained here is skipped as active.
      const sweepOrphanedSessions = Effect.gen(function* () {
        const active = yield* execution.active
        const suspended = (yield* store.listSuspended()).filter((sessionID) => !active.has(sessionID))
        if (suspended.length > 0)
          yield* Effect.logInfo("adopting orphaned Sessions", { count: suspended.length, sessionIDs: suspended })
        yield* Effect.forEach(
          suspended,
          (sessionID) =>
            Effect.gen(function* () {
              const reservation = yield* execution.reserveRecovery(sessionID)
              if (!reservation) return
              if (!(yield* reservation.active)) return
              if (!(yield* prepareResume(sessionID, reservation.active))) {
                yield* reservation.abandon
                return
              }
              yield* reservation.start
            }).pipe(
              Effect.catchCause((cause) =>
                Effect.logError("Failed to sweep an orphaned Session", { cause, sessionID }),
              ),
            ),
          { concurrency: 8, discard: true },
        )
      })

      return Service.of({
        resumeSuspendedSessions: Effect.gen(function* () {
          const active = yield* execution.active
          const pending = yield* jobs.pendingBackground
          const children = pending.flatMap((background) =>
            background.status === "running" && background.recovery.kind === "subagent"
              ? [background.recovery.childSessionID]
              : [],
          )
          yield* store.releaseChildClaims(children)
          const reservations = new Map(
            (yield* Effect.forEach(
              (yield* store.listSuspended()).filter((sessionID) => !active.has(sessionID)),
              Effect.fnUntraced(function* (sessionID) {
                const reservation = yield* execution.reserveRecovery(sessionID)
                return reservation ? [[sessionID, reservation] as const] : []
              }),
            )).flat(),
          )
          yield* WorkflowStore.interruptAll(db)
          const recoverable = pending.flatMap((background) =>
            background.recovery.kind === "subagent" ? [background.recovery] : [],
          )
          // Pending terminal notices still own settlement of their exact task generation.
          // Only old markers without task identity retain session-wide compatibility.
          yield* tasks.recover(
            (task) =>
              !recoverable.some((recovery) =>
                recovery.taskID === undefined
                  ? recovery.childSessionID === task.sessionID
                  : recovery.taskID === task.id,
              ),
            "Interrupted by a server restart",
          )
          const notifications = yield* Effect.forEach(
            // Admit shell outcomes before a recovered child can start its first model request.
            pending.toSorted((a, b) => Number(a.recovery.kind === "subagent") - Number(b.recovery.kind === "subagent")),
            Effect.fnUntraced(function* (background) {
              if ((yield* jobs.get(background.id))?.status === "running") return
              const recovery = background.recovery
              if (recovery.kind === "subagent") return yield* recoverSubagent(background, recovery, reservations)
              yield* recoverShell(background, recovery)
            }),
          )
          const terminal = notifications.filter(
            (notification): notification is NonNullable<typeof notification> => notification !== undefined,
          )
          const recoveries = [...reservations].map(([sessionID, reservation]) =>
            Effect.gen(function* () {
              yield* Effect.forEach(
                terminal.filter((notification) => notification.parentID === sessionID),
                (notification) => notification.deliver,
                { discard: true },
              )
              if (!(yield* reservation.active)) return
              if (!(yield* prepareResume(sessionID, reservation.active))) {
                yield* reservation.abandon
                return
              }
              yield* reservation.start
            }).pipe(
              // Keep the parent's process-local reservation and durable claim when a required
              // completion cannot be admitted. A later explicit stop can release it safely.
              Effect.catchCause((cause) =>
                Effect.logError("Failed to prepare recovered Session", { cause, sessionID }),
              ),
            ),
          )
          const unowned = terminal
            .filter((notification) => !notification.parentID || !reservations.has(notification.parentID))
            .map((notification) =>
              notification.deliver.pipe(
                Effect.catchCause((cause) =>
                  Effect.logError("Failed to deliver recovered subagent completion", { cause }),
                ),
              ),
            )
          if (recoveries.length + unowned.length > 0)
            yield* Effect.forEach([...recoveries, ...unowned], (recovery) => recovery, {
              concurrency: 8,
              discard: true,
            }).pipe(Effect.forkIn(scope), Effect.asVoid)
        }),
        sweepOrphanedSessions,
      })
    }),
  )

export const node = makeGlobalNode({
  service: Service,
  layer: layer(),
  deps: [SessionStore.node, SessionExecution.node, Bus.node, Job.node, Session.node, Task.node, Database.node],
})
