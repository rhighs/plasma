export * as Watch from "./watch.js"

import { Cause, Clock, Context, Effect, Exit, Layer, Schema, Scope, Stream, SynchronizedRef } from "effect"
import type { Shell as ShellSchema } from "@supercode/schema/shell"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Bus } from "./bus.js"
import { Instance } from "./instance/service.js"
import { Plugin } from "./plugin/service.js"
import { Session } from "./session.js"
import { SessionEvent } from "./session/event.js"
import { SessionSchema } from "./session/schema.js"
import { Shell } from "./shell.js"
import { Workflow } from "./workflow.js"
import { WatchBatch } from "./watch/batch.js"
import { WatchSchema } from "./watch/schema.js"

export const DEFAULT_IDLE_TIMEOUT_MS = 30 * 60 * 1_000
export const DEFAULT_MAX_RUNTIME_MS = 4 * 60 * 60 * 1_000
export const DEFAULT_MAX_INJECTIONS = 100
export const DEFAULT_WINDOW_MS = 10_000
export const DEFAULT_POLL_MS = 500
export const DEFAULT_RESTART_BACKOFF_MS = 1_000
/** Matching lines parsed from the spool per poll; skipped lines stay readable at the spool path. */
const POLL_LINES = 2_000
/** Stopped watchers retained for visibility per process. */
const STOPPED_LIMIT = 25

export type Info = WatchSchema.Info

export type StartInput = {
  readonly sessionID: SessionSchema.ID
  readonly command: string
  readonly cwd?: string
  /** Regex a line must match; absent or empty watches every line. */
  readonly pattern?: string
  readonly idleTimeoutMs?: number
  readonly maxRuntimeMs?: number
  /** Injections after which the watcher stops; zero disables. */
  readonly maxInjections?: number
  /** Named workflow started with each injected batch as input. */
  readonly workflow?: string
  /** Batching window; one item per window while matching lines arrive. */
  readonly windowMs?: number
  readonly pollMs?: number
  readonly restartBackoffMs?: number
}

export class InvalidPatternError extends Schema.TaggedError<InvalidPatternError>()("Watch.InvalidPatternError", {
  pattern: Schema.String,
  message: Schema.String,
}) {}

type Active = {
  readonly id: WatchSchema.ID
  readonly sessionID: SessionSchema.ID
  readonly command: string
  readonly cwd: string
  readonly pattern?: string
  readonly regex?: RegExp
  readonly idleTimeoutMs: number
  readonly maxRuntimeMs: number
  readonly maxInjections: number
  readonly workflow?: string
  readonly windowMs: number
  readonly pollMs: number
  readonly restartBackoffMs: number
  readonly startedAt: number
  state: WatchSchema.State
  reason?: string
  /** True while paused by the idle timeout, so Session activity may auto-resume it. */
  autoPaused: boolean
  stopRequested?: string
  restarts: number
  injections: number
  workflowRuns: number
  matched: number
  suppressed: number
  lastLine?: string
  spool?: string
  shell?: Shell.Interface
  shellID?: ShellSchema.ID
  cursor: number
  carry: string
  batch: WatchBatch.State
  /** Admitted lines per flush, pruned to the rolling minute. */
  minute: { at: number; lines: number }[]
  scope?: Scope.Closeable
}

export interface Interface {
  readonly start: (input: StartInput) => Effect.Effect<Info, Session.NotFoundError | InvalidPatternError>
  readonly list: (sessionID?: SessionSchema.ID) => Effect.Effect<Info[]>
  readonly get: (id: WatchSchema.ID) => Effect.Effect<Info | undefined>
  readonly stop: (id: WatchSchema.ID, reason?: string) => Effect.Effect<Info | undefined>
  readonly pause: (id: WatchSchema.ID, reason?: string) => Effect.Effect<Info | undefined>
  readonly resume: (id: WatchSchema.ID) => Effect.Effect<Info | undefined>
  readonly stopSession: (sessionID: SessionSchema.ID, reason?: string) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Watch") {}

const snapshot = (active: Active): Info => ({
  id: active.id,
  sessionID: active.sessionID,
  command: active.command,
  cwd: active.cwd,
  ...(active.pattern === undefined ? {} : { pattern: active.pattern }),
  state: active.state,
  ...(active.reason === undefined ? {} : { reason: active.reason }),
  idleTimeoutMs: active.idleTimeoutMs,
  maxRuntimeMs: active.maxRuntimeMs,
  restarts: active.restarts,
  injections: active.injections,
  maxInjections: active.maxInjections,
  ...(active.workflow === undefined ? {} : { workflow: active.workflow }),
  workflowRuns: active.workflowRuns,
  matched: active.matched,
  suppressed: active.suppressed,
  ...(active.lastLine === undefined ? {} : { lastLine: active.lastLine }),
  ...(active.spool === undefined ? {} : { spool: active.spool }),
  started: active.startedAt,
})

const describeExit = (info: ShellSchema.Info | undefined) => {
  if (info === undefined) return "output capture was removed"
  if (info.status === "exited") return `command exited with code ${info.exit ?? "unknown"}`
  if (info.status === "killed") return `command was killed${info.signal ? ` (${info.signal})` : ""}`
  return `command ended (${info.status})`
}

/**
 * Session-scoped long-running command supervision: matching output is normalised,
 * batched, and queued into the Session; it never steers or interrupts. Watchers
 * are process-local; their raw output spool survives at `Info.spool`.
 */
export const make = Effect.fn("Watch.make")(function* () {
  const sessions = yield* Session.Service
  const workflows = yield* Workflow.Service
  const instances = yield* Instance.Service
  const bus = yield* Bus.Service
  const scope = yield* Scope.Scope
  const watchers = yield* SynchronizedRef.make(new Map<WatchSchema.ID, Active>())
  const activity = yield* SynchronizedRef.make(new Map<SessionSchema.ID, number>())

  const publish = (active: Active, type: "started" | "updated") => {
    const data = { sessionID: active.sessionID, watch: snapshot(active) }
    return type === "started"
      ? bus.publish(SessionEvent.Watch.Started, data)
      : bus.publish(SessionEvent.Watch.Updated, data)
  }

  const kill = Effect.fnUntraced(function* (active: Active) {
    if (active.shell === undefined || active.shellID === undefined) return
    yield* active.shell.remove(active.shellID).pipe(Effect.catchTag("Shell.NotFoundError", () => Effect.void))
  })

  /** Marks a watcher stopped, kills its command, and publishes the terminal state. */
  const end = Effect.fnUntraced(function* (active: Active, reason: string) {
    if (active.state === "stopped") return
    active.state = "stopped"
    active.reason = reason
    yield* kill(active)
    yield* publish(active, "updated")
  })

  const stopped = (active: Active) => active.state === "stopped" || active.stopRequested !== undefined

  const sink = Effect.fnUntraced(function* (active: Active, text: string, lines: number) {
    const spool = active.spool
    yield* sessions
      .synthetic({
        sessionID: active.sessionID,
        text: [text, ...(spool === undefined ? [] : [`spool: ${spool}`])].join("\n"),
        description: `watch ${active.id}: ${active.command}`,
        metadata: {
          source: "watch",
          watchID: active.id,
          command: active.command,
          lines,
          ...(spool === undefined ? {} : { spool }),
        },
        // Watcher output lands at turn boundaries through the durable inbox, never as a steer.
        delivery: "queue",
      })
      .pipe(
        Effect.catchTag("Session.NotFoundError", () => end(active, "session ended")),
        Effect.catchTag("Session.SyntheticConflictError", () => Effect.void),
      )
    active.injections = active.injections + 1
    if (active.workflow !== undefined && !stopped(active)) {
      const busy = (yield* workflows.list({ sessionID: active.sessionID, active: true })).length > 0
      if (!busy) {
        const run = yield* workflows
          .start({ sessionID: active.sessionID, workflow: active.workflow, input: text })
          .pipe(Effect.option)
        if (run._tag === "Some") active.workflowRuns = active.workflowRuns + 1
      }
    }
    yield* publish(active, "updated")
    if (active.maxInjections > 0 && active.injections >= active.maxInjections)
      yield* end(active, `injection budget ${active.maxInjections} reached`)
  })

  const open = Effect.fnUntraced(function* (active: Active) {
    const session = yield* sessions.get(active.sessionID)
    const shell = yield* instances.provide(session)(Plugin.awaitActivation.pipe(Effect.andThen(Shell.Service)))
    const started = yield* shell.create({
      command: active.command,
      cwd: active.cwd,
      timeout: 0,
      metadata: { sessionID: active.sessionID, watchID: active.id },
    })
    active.shell = shell
    active.shellID = started.id
    active.spool = started.file
    active.cursor = 0
    active.carry = ""
    active.batch = WatchBatch.empty(yield* Clock.currentTimeMillis)
    yield* publish(active, "updated")
    return shell
  })

  const flush = Effect.fnUntraced(function* (active: Active, now: number) {
    const used = active.minute.reduce((sum, entry) => sum + entry.lines, 0)
    const flushed = WatchBatch.flush(active.batch, { now, windowMs: active.windowMs, used })
    active.batch = flushed.state
    active.suppressed = active.suppressed + flushed.suppressed
    if (flushed.item === undefined) return
    active.minute.push({ at: now, lines: flushed.lines })
    yield* sink(active, flushed.item, flushed.lines)
  })

  const tick = Effect.fnUntraced(function* (active: Active, now: number, terminal = false) {
    active.minute = active.minute.filter((entry) => now - entry.at < WatchBatch.MINUTE_MS)
    if (active.maxRuntimeMs > 0 && now - active.startedAt >= active.maxRuntimeMs)
      return yield* end(active, `max runtime ${Math.round(active.maxRuntimeMs / 1_000)}s reached`)
    if (active.state === "paused") {
      if (terminal && active.autoPaused) return
      if (WatchBatch.due(active.batch, now, active.windowMs)) active.batch = WatchBatch.empty(now)
      return
    }
    if (WatchBatch.due(active.batch, now, active.windowMs)) {
      yield* flush(active, now)
    }
    if (terminal) return
    const idleSince = (yield* SynchronizedRef.get(activity)).get(active.sessionID) ?? active.startedAt
    if (active.idleTimeoutMs > 0 && now - idleSince >= active.idleTimeoutMs && active.state === "running") {
      active.state = "paused"
      active.reason = `session idle for ${Math.round(active.idleTimeoutMs / 1_000)}s`
      active.autoPaused = true
      yield* publish(active, "updated")
    }
  })

  const poll = Effect.fnUntraced(function* (active: Active, shell: Shell.Interface, terminal = false) {
    if (active.shellID === undefined) return
    while (true) {
      const page = yield* shell
        .output(active.shellID, { cursor: active.cursor })
        .pipe(Effect.catchTag("Shell.NotFoundError", () => Effect.succeed(undefined)))
      if (page === undefined) return
      active.cursor = page.cursor
      if (page.output.length > 0 || (terminal && active.carry.length > 0)) {
        const lines = (active.carry + page.output).split("\n")
        active.carry = lines.pop() ?? ""
        const complete =
          terminal && active.cursor >= page.size && active.carry.length > 0 ? [...lines, active.carry] : lines
        if (terminal && active.cursor >= page.size) active.carry = ""
        for (const line of complete.slice(-POLL_LINES)) {
          if (active.regex !== undefined && !active.regex.test(line)) continue
          active.matched = active.matched + 1
          active.lastLine = WatchBatch.limit(line)
          if (active.state === "running" || (terminal && active.autoPaused))
            active.batch = WatchBatch.push(active.batch, line)
        }
      }
      if (!terminal || active.cursor >= page.size) break
    }
    yield* tick(active, yield* Clock.currentTimeMillis, terminal)
  })

  /** Resolves once the command reaches a terminal status, or early when the watcher stopped itself. */
  const monitor = Effect.fnUntraced(function* (active: Active, shell: Shell.Interface) {
    const shellID = active.shellID!
    const watching = Effect.gen(function* () {
      while (true) {
        yield* Effect.sleep(active.pollMs)
        yield* poll(active, shell)
        if (active.state === "stopped") return undefined
        const info = yield* shell
          .get(shellID)
          .pipe(Effect.catchTag("Shell.NotFoundError", () => Effect.succeed(undefined)))
        if (info !== undefined && info.status !== "running")
          return yield* shell
            .wait(shellID)
            .pipe(Effect.catchTag("Shell.NotFoundError", () => Effect.succeed(undefined)))
      }
    })
    const waited = shell.wait(shellID).pipe(Effect.catchTag("Shell.NotFoundError", () => Effect.succeed(undefined)))
    return yield* Effect.raceFirst(watching, waited)
  })

  const supervise = (active: Active) =>
    Effect.gen(function* () {
      while (true) {
        const opened = yield* open(active).pipe(Effect.exit)
        if (Exit.isFailure(opened))
          return yield* end(
            active,
            `could not start command: ${
              Cause.prettyErrors(opened.cause)
                .map((error) => error.message)
                .join("; ") || "unknown error"
            }`,
          )
        const terminal = yield* monitor(active, opened.value)
        if (stopped(active)) return
        // Shell.wait resolves only after the output stream closes, so terminal draining can consume every page.
        yield* poll(active, opened.value, true)
        if (stopped(active)) return
        if (active.state === "running" || active.autoPaused) yield* flush(active, yield* Clock.currentTimeMillis)
        if (stopped(active)) return
        if (terminal?.status === "exited" && terminal.exit === 0) return yield* end(active, "command finished")
        if (active.restarts >= 1) return yield* end(active, `${describeExit(terminal)}; restart failed`)
        active.restarts = active.restarts + 1
        yield* publish(active, "updated")
        yield* Effect.sleep(active.restartBackoffMs)
      }
    }).pipe(Effect.onInterrupt(() => kill(active)))

  /** Session activity: refreshes the idle clock and wakes watchers paused by the idle timeout. */
  const observed = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, now: number) {
    yield* SynchronizedRef.update(activity, (map) => new Map(map).set(sessionID, now))
    const map = yield* SynchronizedRef.get(watchers)
    yield* Effect.forEach(
      [...map.values()].filter((active) => active.sessionID === sessionID && active.autoPaused),
      (active: Active) =>
        Effect.gen(function* () {
          active.state = "running"
          active.reason = undefined
          active.autoPaused = false
          active.batch = WatchBatch.empty(now)
          yield* publish(active, "updated")
        }),
      { discard: true },
    )
  })

  const stopActive = Effect.fnUntraced(function* (active: Active, reason: string) {
    active.stopRequested = reason
    if (active.scope !== undefined) yield* Scope.close(active.scope, Exit.void)
    yield* end(active, reason)
  })

  const stopSession = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, reason: string) {
    const map = yield* SynchronizedRef.get(watchers)
    yield* Effect.forEach(
      [...map.values()].filter((active) => active.sessionID === sessionID && active.state !== "stopped"),
      (active: Active) => stopActive(active, reason),
      { discard: true },
    )
  })

  yield* Effect.gen(function* () {
    yield* Stream.runForEach(bus.subscribe(), (event) =>
      Effect.gen(function* () {
        if (event.type.startsWith("session.watch.")) return
        const sessionID = (event.data as { sessionID?: unknown }).sessionID
        if (typeof sessionID !== "string") return
        const id = SessionSchema.ID.make(sessionID)
        if (event.type === "session.deleted") return yield* stopSession(id, "session ended")
        yield* observed(id, yield* Clock.currentTimeMillis)
      }),
    )
  }).pipe(
    Effect.catchCause((cause) => Effect.logError("Watch event observer failed", { cause })),
    Effect.forkIn(scope, { startImmediately: true }),
  )

  const register = (map: Map<WatchSchema.ID, Active>, active: Active) => {
    const next = new Map(map).set(active.id, active)
    const stopped = [...next.values()].filter((item) => item.state === "stopped")
    for (const stale of stopped.slice(0, Math.max(0, stopped.length - STOPPED_LIMIT))) next.delete(stale.id)
    return next
  }

  const start: Interface["start"] = Effect.fn("Watch.start")(function* (input) {
    const session = yield* sessions.get(input.sessionID)
    const pattern = input.pattern?.trim()
    const regex =
      pattern === undefined || pattern.length === 0
        ? undefined
        : yield* Effect.try({
            try: () => new RegExp(pattern),
            catch: () => new InvalidPatternError({ pattern, message: `Invalid regular expression: ${pattern}` }),
          })
    const startedAt = yield* Clock.currentTimeMillis
    const active: Active = {
      id: WatchSchema.ID.create(),
      sessionID: session.id,
      command: input.command,
      cwd: input.cwd ?? session.location.directory,
      ...(pattern === undefined || pattern.length === 0 ? {} : { pattern }),
      ...(regex === undefined ? {} : { regex }),
      idleTimeoutMs: input.idleTimeoutMs ?? DEFAULT_IDLE_TIMEOUT_MS,
      maxRuntimeMs: input.maxRuntimeMs ?? DEFAULT_MAX_RUNTIME_MS,
      maxInjections: input.maxInjections ?? DEFAULT_MAX_INJECTIONS,
      ...(input.workflow?.trim() ? { workflow: input.workflow.trim() } : {}),
      windowMs: input.windowMs ?? DEFAULT_WINDOW_MS,
      pollMs: input.pollMs ?? DEFAULT_POLL_MS,
      restartBackoffMs: input.restartBackoffMs ?? DEFAULT_RESTART_BACKOFF_MS,
      startedAt,
      state: "running",
      autoPaused: false,
      restarts: 0,
      injections: 0,
      workflowRuns: 0,
      matched: 0,
      suppressed: 0,
      cursor: 0,
      carry: "",
      batch: WatchBatch.empty(startedAt),
      minute: [],
    }
    const watcherScope = yield* Scope.fork(scope)
    active.scope = watcherScope
    yield* SynchronizedRef.update(watchers, (map) => register(map, active))
    yield* publish(active, "started")
    yield* supervise(active).pipe(Effect.forkIn(watcherScope, { startImmediately: true }))
    return snapshot(active)
  })

  const stop: Interface["stop"] = Effect.fn("Watch.stop")(function* (id, reason) {
    const active = (yield* SynchronizedRef.get(watchers)).get(id)
    if (active === undefined) return undefined
    if (active.state !== "stopped") yield* stopActive(active, reason ?? "stopped")
    return snapshot(active)
  }, Effect.uninterruptible)

  const pause: Interface["pause"] = Effect.fn("Watch.pause")(function* (id, reason) {
    const active = (yield* SynchronizedRef.get(watchers)).get(id)
    if (active === undefined || active.state === "stopped") return active === undefined ? undefined : snapshot(active)
    active.state = "paused"
    active.reason = reason ?? "paused"
    active.autoPaused = false
    yield* publish(active, "updated")
    return snapshot(active)
  }, Effect.uninterruptible)

  const resume: Interface["resume"] = Effect.fn("Watch.resume")(function* (id) {
    const active = (yield* SynchronizedRef.get(watchers)).get(id)
    if (active === undefined) return undefined
    if (active.state === "paused") {
      const now = yield* Clock.currentTimeMillis
      yield* SynchronizedRef.update(activity, (map) => new Map(map).set(active.sessionID, now))
      active.state = "running"
      active.reason = undefined
      active.autoPaused = false
      active.batch = WatchBatch.empty(now)
      yield* publish(active, "updated")
    }
    return snapshot(active)
  }, Effect.uninterruptible)

  return Service.of({
    start,
    list: (sessionID) =>
      SynchronizedRef.get(watchers).pipe(
        Effect.map((map) =>
          [...map.values()].filter((active) => sessionID === undefined || active.sessionID === sessionID).map(snapshot),
        ),
      ),
    get: (id) =>
      SynchronizedRef.get(watchers).pipe(
        Effect.map((map) => {
          const active = map.get(id)
          return active === undefined ? undefined : snapshot(active)
        }),
      ),
    stop,
    pause,
    resume,
    stopSession: Effect.fn("Watch.stopSession")((sessionID, reason) => stopSession(sessionID, reason ?? "stopped")),
  })
})

const layer = Layer.effect(Service, make())

export const node = makeGlobalNode({
  service: Service,
  layer,
  deps: [Session.node, Instance.node, Bus.node, Workflow.node],
})
