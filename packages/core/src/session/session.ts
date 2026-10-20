export * as Session from "./session.js"

import { DateTime, Effect, Fiber, Scope } from "effect"
import type { Agent } from "@supercode/schema/agent"
import type { Model } from "@supercode/schema/model"
import type { Permission } from "@supercode/schema/permission"
import type { Task } from "@supercode/schema/task"
import { Event } from "@supercode/schema/event"
import { FSUtil } from "@supercode/util/fs-util"
import { Bus } from "../bus.js"
import { Database } from "../database/database.js"
import { Instance } from "../instance/service.js"
import { ShellResult } from "../shell/result.js"
import type { Skill } from "../skill.js"
import {
  BusyError,
  CompactionConflictError,
  InboxConflictError,
  NotFoundError,
  PromptConflictError,
  SyntheticConflictError,
} from "./error.js"
import { SessionEvent } from "./event.js"
import { SessionExecution } from "./execution.js"
import { SessionExecutionKind } from "./execution-kind.js"
import { SessionInbox } from "./inbox.js"
import { SessionMessage } from "./message.js"
import { SessionPrompt } from "./prompt.js"
import { SessionRevert } from "./revert.js"
import { SessionShell } from "./shell.js"
import { SessionSkill } from "./skill.js"
import { SessionSchema } from "./schema.js"
import { SessionStore } from "./store.js"

type PromptRequest = SessionPrompt.Input & {
  id?: SessionMessage.ID
  resume?: boolean
  /** Explicit continuation may reserve an idle Session only while this terminal outcome still holds. */
  onlyIfIdle?: {
    readonly outcome: "interrupted" | "failed"
    readonly idle?: number
    readonly taskID: Task.ID
    readonly agent: SessionSchema.Info["agent"]
    readonly model: SessionSchema.Info["model"]
  }
}

/**
 * Build once in the host Scope: `const sessions = yield* Session.make()`.
 * Use `sessions.forSession(id)` for handles that share host services and reload current state.
 */
export const make = Effect.fn("Session.make")(function* () {
  const bus = yield* Bus.Service
  const database = yield* Database.Service
  const store = yield* SessionStore.Service
  const instances = yield* Instance.Service
  const execution = yield* SessionExecution.Service
  const admission = yield* SessionInbox.Service
  const fs = yield* FSUtil.Service
  const scope = yield* Scope.Scope

  const get = Effect.fn("Session.get")(function* (sessionID: SessionSchema.ID) {
    const session = yield* store.get(sessionID)
    if (!session) return yield* new NotFoundError({ sessionID })
    return session
  })
  const message = Effect.fn("Session.message")(function* (sessionID: SessionSchema.ID, messageID: SessionMessage.ID) {
    const stored = yield* store.message(messageID)
    return stored?.sessionID === sessionID ? stored.message : undefined
  })
  const view = Effect.fn("Session.view")(function* (sessionID: SessionSchema.ID, input: { idle: number }) {
    const session = yield* get(sessionID)
    if (
      session.time.idle === undefined ||
      input.idle > DateTime.toEpochMillis(session.time.idle) ||
      (session.time.viewed !== undefined && DateTime.toEpochMillis(session.time.viewed) >= input.idle)
    )
      return
    yield* bus.publish(SessionEvent.Viewed, { sessionID, idle: input.idle })
  })
  const rename = Effect.fn("Session.rename")(function* (sessionID: SessionSchema.ID, input: { title: string }) {
    yield* get(sessionID)
    yield* bus.publish(SessionEvent.Renamed, { sessionID, title: input.title })
  })
  const setMetadata = Effect.fn("Session.setMetadata")(function* (
    sessionID: SessionSchema.ID,
    input: { metadata: SessionSchema.Metadata },
  ) {
    yield* get(sessionID)
    yield* bus.publish(SessionEvent.MetadataUpdated, { sessionID, metadata: input.metadata })
  })
  const setPermissions = Effect.fn("Session.setPermissions")(function* (
    sessionID: SessionSchema.ID,
    input: { permissions: Permission.Ruleset },
  ) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    yield* bus.publish(SessionEvent.Permissions, { sessionID, permissions: input.permissions })
  })
  const switchAgent = Effect.fn("Session.switchAgent")(function* (
    sessionID: SessionSchema.ID,
    input: { agent: Agent.ID },
  ) {
    const session = yield* get(sessionID)
    yield* bus.publish(SessionEvent.AgentSelected, { sessionID, agent: input.agent, previous: session.agent })
  })
  const switchModel = Effect.fn("Session.switchModel")(function* (
    sessionID: SessionSchema.ID,
    input: { model: Model.Ref },
  ) {
    const session = yield* get(sessionID)
    if (
      session.model?.providerID === input.model.providerID &&
      session.model.id === input.model.id &&
      (session.model.variant ?? "default") === (input.model.variant ?? "default")
    )
      return
    yield* bus.publish(SessionEvent.ModelSelected, { sessionID, model: input.model, previous: session.model })
  })
  const mutatePending = (
    sessionID: SessionSchema.ID,
    inboxID: SessionMessage.ID,
    mutation: (input: {
      readonly id: SessionMessage.ID
      readonly sessionID: SessionSchema.ID
    }) => Effect.Effect<void, SessionInbox.LifecycleConflict>,
  ) =>
    Effect.gen(function* () {
      const session = yield* get(sessionID)
      yield* SessionExecutionKind.requireNative(session)
      return yield* mutation({ sessionID, id: inboxID })
    }).pipe(
      Effect.catchTag("SessionInbox.LifecycleConflict", () =>
        Effect.gen(function* () {
          yield* get(sessionID)
          return yield* new InboxConflictError({ sessionID, inboxID })
        }),
      ),
    )

  const inbox = Effect.fn("Session.inbox")(function* (sessionID: SessionSchema.ID) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    return yield* admission.list(sessionID)
  })
  const cancelInbox = Effect.fn("Session.cancelInbox")(
    (sessionID: SessionSchema.ID, inboxID: SessionMessage.ID) => mutatePending(sessionID, inboxID, admission.cancel),
    Effect.uninterruptible,
  )
  const steerInbox = Effect.fn("Session.steerInbox")(function* (
    sessionID: SessionSchema.ID,
    inboxID: SessionMessage.ID,
  ) {
    yield* mutatePending(sessionID, inboxID, admission.steer)
    yield* execution.wake(sessionID)
  }, Effect.uninterruptible)
  const queueInbox = Effect.fn("Session.queueInbox")(
    (sessionID: SessionSchema.ID, inboxID: SessionMessage.ID) => mutatePending(sessionID, inboxID, admission.queue),
    Effect.uninterruptible,
  )
  /** New work accepts a staged revert. Callers hold `SessionInbox.serialized` for the Session. */
  const commitStaged = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    if (session.revert) yield* SessionRevert.commit(bus, session)
  })
  const prompt = Effect.fn("Session.prompt")((sessionID: SessionSchema.ID, input: PromptRequest) =>
    Effect.uninterruptibleMask((restore) =>
      Effect.gen(function* () {
        const session = yield* get(sessionID)
        yield* SessionExecutionKind.requireNative(session)
        const messageID = input.id ?? SessionMessage.ID.create()
        const wake = input.resume !== false ? execution.wake(sessionID) : Effect.void
        return yield* Effect.gen(function* () {
          const existing = yield* admission.reconcile({
            id: messageID,
            sessionID: session.id,
            type: "user",
            delivery: input.delivery ?? "steer",
          })
          if (existing) return yield* wake.pipe(Effect.as(existing))
          const item = yield* restore(
            SessionPrompt.prepare({ session, messageID, input }).pipe(
              Effect.provideService(Instance.Service, instances),
              Effect.provideService(FSUtil.Service, fs),
            ),
          )
          // Commit a staged revert only after preparation succeeds, before admitting new work.
          // Admission and its wakeup share the revert lock, so staging either precedes both or sees a busy Session.
          return yield* SessionInbox.serialized(
            sessionID,
            Effect.gen(function* () {
              if (input.onlyIfIdle) {
                const current = yield* get(sessionID)
                if (
                  (yield* execution.isActive(sessionID)) ||
                  (yield* admission.list(sessionID)).length > 0 ||
                  current.outcome !== input.onlyIfIdle.outcome ||
                  current.agent !== input.onlyIfIdle.agent ||
                  current.model?.providerID !== input.onlyIfIdle.model?.providerID ||
                  current.model?.id !== input.onlyIfIdle.model?.id ||
                  current.model?.variant !== input.onlyIfIdle.model?.variant ||
                  (current.time.idle && DateTime.toEpochMillis(current.time.idle)) !== input.onlyIfIdle.idle ||
                  current.time.archived !== undefined ||
                  current.agent === undefined
                )
                  return yield* new BusyError({ sessionID })
              }
              yield* commitStaged(sessionID)
              const admitted = yield* admission.admit({
                id: messageID,
                sessionID: session.id,
                item,
                ...(input.onlyIfIdle
                  ? {
                      resume: {
                        intent: { taskID: input.onlyIfIdle.taskID, requesterID: session.parentID ?? sessionID },
                        claim: store.claim(sessionID),
                      },
                    }
                  : {}),
              })
              yield* wake
              return admitted
            }),
          )
        }).pipe(
          Effect.catchTag("SessionInbox.LifecycleConflict", () => new PromptConflictError({ sessionID, messageID })),
          Effect.catchTag("Session.BusyError", () => new PromptConflictError({ sessionID, messageID })),
        )
      }),
    ),
  )
  const shell = Effect.fn("Session.shell")(function* (
    sessionID: SessionSchema.ID,
    input: { id?: SessionMessage.ID; command: string },
  ) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    // The server owns completion recording even if the submitting client disconnects.
    const running = yield* Effect.gen(function* () {
      const started = yield* SessionInbox.serialized(
        sessionID,
        Effect.gen(function* () {
          yield* commitStaged(sessionID)
          const started = yield* SessionShell.start({ session, command: input.command }).pipe(
            Effect.provideService(Instance.Service, instances),
            Effect.tapError((error) =>
              synthetic(sessionID, {
                text: `User shell command failed to start:\n${input.command}\n\n${error.message}`,
                description: input.command,
                metadata: { source: "shell", state: "error" },
                resume: false,
              }),
            ),
            Effect.orDie,
          )
          yield* bus.publish(
            SessionEvent.Shell.Started,
            {
              sessionID,
              shell: started.info,
            },
            { id: input.id ? Event.ID.make(input.id.replace(/^msg_/, "evt_")) : undefined },
          )
          return started
        }),
      )
      const terminal = yield* started.result
      const preview = yield* started.output
      yield* bus.publish(SessionEvent.Shell.Ended, {
        sessionID,
        shell: terminal.info,
        output: preview,
      })
      yield* synthetic(sessionID, {
        ...ShellResult.userNotification(terminal),
        resume: false,
      }).pipe(
        Effect.catchTag("Session.NotFoundError", () => Effect.void),
        Effect.orDie,
      )
    }).pipe(Effect.forkIn(scope, { startImmediately: true }))
    yield* Fiber.join(running)
  })
  const skill = Effect.fn("Session.skill")(function* (
    sessionID: SessionSchema.ID,
    input: { messageID?: SessionMessage.ID; skill: Skill.ID; resume?: boolean },
  ) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    const skill = yield* SessionSkill.get({ session, skill: input.skill }).pipe(
      Effect.provideService(Instance.Service, instances),
    )
    yield* SessionInbox.serialized(
      sessionID,
      Effect.gen(function* () {
        yield* commitStaged(sessionID)
        yield* bus.publish(
          SessionEvent.Skill.Activated,
          {
            sessionID,
            id: skill.id,
            name: skill.name,
            text: skill.content,
          },
          { id: input.messageID ? Event.ID.make(input.messageID.replace(/^msg_/, "evt_")) : undefined },
        )
      }),
    )
    if (input.resume !== false)
      yield* execution
        .resume(sessionID)
        .pipe(Effect.ignore, Effect.forkIn(scope, { startImmediately: true }), Effect.asVoid)
  })
  const compact = Effect.fn("Session.compact")(function* (
    sessionID: SessionSchema.ID,
    input: { id?: SessionMessage.ID; delivery?: SessionInbox.Delivery },
  ) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    const inputID = input.id ?? SessionMessage.ID.create()
    return yield* SessionInbox.serialized(
      sessionID,
      Effect.gen(function* () {
        yield* commitStaged(sessionID)
        const admitted = yield* admission.admitSerializedCompaction({
          id: inputID,
          sessionID,
          delivery: input.delivery ?? "steer",
        })
        yield* execution.wake(sessionID)
        return admitted
      }),
    ).pipe(Effect.catchTag("SessionInbox.LifecycleConflict", () => new CompactionConflictError({ sessionID, inputID })))
  })
  const wait = Effect.fn("Session.wait")(function* (sessionID: SessionSchema.ID) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    yield* execution.awaitIdle(sessionID)
  })
  const resume = Effect.fn("Session.resume")(function* (sessionID: SessionSchema.ID) {
    const session = yield* get(sessionID)
    yield* SessionExecutionKind.requireNative(session)
    yield* execution.resume(sessionID)
  })
  const synthetic = Effect.fn("Session.synthetic")(
    (
      sessionID: SessionSchema.ID,
      input: {
        id?: SessionMessage.ID
        text: string
        description?: string
        metadata?: Record<string, unknown>
        delivery?: SessionInbox.Delivery
        resume?: boolean
      },
    ) =>
      Effect.uninterruptible(
        Effect.gen(function* () {
          const session = yield* get(sessionID)
          yield* SessionExecutionKind.requireNative(session)
          const inputID = input.id ?? SessionMessage.ID.create()
          const admittedInput = {
            type: "synthetic",
            payload: SessionInbox.SyntheticPayload.make({
              text: input.text,
              description: input.description,
              metadata: input.metadata,
            }),
            delivery: SessionInbox.Delivery.make(input.delivery ?? "steer"),
          } satisfies SessionInbox.Item
          const admitted = yield* admission
            .admit({
              id: inputID,
              sessionID,
              item: admittedInput,
            })
            .pipe(
              Effect.catchTag(
                "SessionInbox.LifecycleConflict",
                () => new SyntheticConflictError({ sessionID, inputID }),
              ),
            )
          if (input.resume !== false && !(yield* get(sessionID)).revert) yield* execution.wake(sessionID)
          return admitted
        }),
      ),
  )
  const interrupt = Effect.fn("Session.interrupt")(
    (sessionID: SessionSchema.ID, options?: { readonly resume?: boolean; readonly awaitSettlement?: boolean }) =>
      Effect.uninterruptible(
        Effect.gen(function* () {
          const session = yield* get(sessionID)
          yield* SessionExecutionKind.requireNative(session)
          return yield* execution.interrupt(sessionID, options)
        }),
      ),
  )
  // Revert transitions share the inbox lock with admission and delivery, and run to completion once they hold it:
  // an interrupted restore would leave files partly reverted with no durable record of the revert.
  const reverting = <A, E>(
    sessionID: SessionSchema.ID,
    operation: (session: SessionSchema.Info) => Effect.Effect<A, E>,
  ) =>
    SessionInbox.serialized(
      sessionID,
      Effect.uninterruptible(
        Effect.gen(function* () {
          const session = yield* get(sessionID)
          yield* SessionExecutionKind.requireNative(session)
          if (yield* execution.isActive(sessionID)) return yield* new BusyError({ sessionID })
          return yield* operation(session)
        }),
      ),
    )
  const stage = Effect.fn("Session.revert.stage")(
    (sessionID: SessionSchema.ID, input: { messageID: SessionMessage.ID; files?: boolean }) =>
      reverting(sessionID, (session) =>
        SessionRevert.stage({ session, messageID: input.messageID, files: input.files }).pipe(
          Effect.provideService(Instance.Service, instances),
          Effect.provideService(Database.Service, database),
          Effect.provideService(Bus.Service, bus),
        ),
      ),
  )
  const clear = Effect.fn("Session.revert.clear")(function* (sessionID: SessionSchema.ID) {
    yield* reverting(sessionID, (session) =>
      SessionRevert.clear(session).pipe(
        Effect.provideService(Instance.Service, instances),
        Effect.provideService(Database.Service, database),
        Effect.provideService(Bus.Service, bus),
      ),
    )
    return yield* execution.wake(sessionID)
  })
  const commit = Effect.fn("Session.revert.commit")((sessionID: SessionSchema.ID) =>
    reverting(sessionID, (session) => SessionRevert.commit(bus, session)),
  )
  const revert = { stage, clear, commit }
  const operations = {
    get,
    message,
    view,
    rename,
    setMetadata,
    setPermissions,
    switchAgent,
    switchModel,
    inbox,
    prompt,
    synthetic,
    shell,
    skill,
    compact,
    wait,
    resume,
    interrupt,
    cancelInbox,
    steerInbox,
    queueInbox,
    revert,
  }

  const forSession = (sessionID: SessionSchema.ID) => {
    const get = operations.get.bind(undefined, sessionID)
    const message = operations.message.bind(undefined, sessionID)
    const view = operations.view.bind(undefined, sessionID)
    const rename = operations.rename.bind(undefined, sessionID)
    const setMetadata = operations.setMetadata.bind(undefined, sessionID)
    const setPermissions = operations.setPermissions.bind(undefined, sessionID)
    const switchAgent = operations.switchAgent.bind(undefined, sessionID)
    const switchModel = operations.switchModel.bind(undefined, sessionID)
    const inbox = operations.inbox.bind(undefined, sessionID)
    const prompt = operations.prompt.bind(undefined, sessionID)
    const synthetic = operations.synthetic.bind(undefined, sessionID)
    const shell = operations.shell.bind(undefined, sessionID)
    const skill = operations.skill.bind(undefined, sessionID)
    const compact = operations.compact.bind(undefined, sessionID)
    const wait = operations.wait.bind(undefined, sessionID)
    const resume = operations.resume.bind(undefined, sessionID)
    const interrupt = operations.interrupt.bind(undefined, sessionID)
    const cancelInbox = operations.cancelInbox.bind(undefined, sessionID)
    const steerInbox = operations.steerInbox.bind(undefined, sessionID)
    const queueInbox = operations.queueInbox.bind(undefined, sessionID)
    const stage = operations.revert.stage.bind(undefined, sessionID)
    const clear = operations.revert.clear.bind(undefined, sessionID)
    const commit = operations.revert.commit.bind(undefined, sessionID)
    const revert = { stage, clear, commit }

    return {
      id: sessionID,
      get,
      message,
      view,
      rename,
      setMetadata,
      setPermissions,
      switchAgent,
      switchModel,
      inbox,
      prompt,
      synthetic,
      shell,
      skill,
      compact,
      wait,
      resume,
      interrupt,
      cancelInbox,
      steerInbox,
      queueInbox,
      revert,
    }
  }
  return { forSession }
})

export type Handle = ReturnType<Effect.Success<ReturnType<typeof make>>["forSession"]>

// Mirrors the shell tool's in-memory preview safety limit.
