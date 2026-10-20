import { describe, expect, setDefaultTimeout } from "bun:test"
import { mkdirSync, writeFileSync } from "fs"
import path from "path"
import { Context, Deferred, Effect, Layer, Schedule } from "effect"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Location } from "@supercode/core/location"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { SessionRunCoordinator } from "@supercode/core/session/run-coordinator"
import { Shell } from "@supercode/core/shell"
import { Watch } from "@supercode/core/watch"
import { Workflow } from "@supercode/core/workflow"
import { Global } from "@supercode/util/global"
import { tempGlobalLayer } from "./fixture/global"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

// Every test boots a real Location, so watcher start waits for cold plugin activation before spawning.
setDefaultTimeout(20_000)

class ExecutionControl extends Context.Service<
  ExecutionControl,
  {
    started: Deferred.Deferred<void>
    release: Deferred.Deferred<void>
    wakes: Session.ID[]
  }
>()("test/Watch/ExecutionControl") {}

const controlLayer = Layer.effect(
  ExecutionControl,
  Effect.gen(function* () {
    return { started: yield* Deferred.make<void>(), release: yield* Deferred.make<void>(), wakes: [] }
  }),
)

const executionLayer = Layer.effect(
  SessionExecution.Service,
  Effect.gen(function* () {
    const control = yield* ExecutionControl
    const coordinator = yield* SessionRunCoordinator.make<Session.ID, never>({
      drain: () => Deferred.succeed(control.started, undefined).pipe(Effect.andThen(Deferred.await(control.release))),
    })
    return SessionExecution.Service.of({
      active: coordinator.active,
      isActive: coordinator.isActive,
      resume: coordinator.run,
      reserveRecovery: coordinator.reserve,
      interrupt: (sessionID) => coordinator.interrupt(sessionID),
      awaitIdle: coordinator.awaitIdle,
      wake: (sessionID) =>
        Effect.sync(() => control.wakes.push(sessionID)).pipe(Effect.andThen(coordinator.wake(sessionID))),
    })
  }),
)

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Session.node,
      SessionExecution.node,
      LocationServiceMap.node,
      Watch.node,
      Workflow.node,
    ]),
    [
      SessionExecution.node.replace(executionLayer.pipe(Layer.provide(controlLayer))),
      Global.node.replace(tempGlobalLayer),
      offlineModels,
    ],
  ).pipe(Layer.provideMerge(controlLayer)),
)

const setup = Effect.gen(function* () {
  const tmp = yield* tmpdirScoped()
  const session = yield* Session.Service
  const created = yield* session.create({ location: Location.Ref.make({ directory: AbsolutePath.make(tmp.path) }) })
  const locations = yield* LocationServiceMap.Service
  const shell = yield* Shell.Service.pipe(Effect.provide(locations.get(created.location)))
  return { tmp, session, created, shell, control: yield* ExecutionControl, watch: yield* Watch.Service }
})

/** Repeats an effect until its value satisfies the predicate, failing the test after 8s. */
const until = <A, E, R>(effect: Effect.Effect<A, E, R>, done: (value: A) => boolean) =>
  effect.pipe(Effect.repeat({ until: done, schedule: Schedule.spaced("25 millis") }), Effect.timeout("8 seconds"))

describe("Watch", () => {
  it.live("queues one bounded item per window from a chatty command and never steers", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const command =
        "for i in $(seq 1 20); do printf 'Connection refused to 127.0.0.1:5432 (attempt %s)\\n' \"$i\"; sleep 0.01; done; sleep 5"
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command,
        windowMs: 400,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })
      expect(watcher.state).toBe("running")

      const queued = yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)
      expect(queued).toHaveLength(1)
      // Read the text before toMatchObject, which replaces matched leaves with the expected matcher.
      const text = queued[0].type === "synthetic" ? queued[0].payload.text : ""
      expect(queued[0]).toMatchObject({
        type: "synthetic",
        delivery: "queue",
        payload: {
          description: `watch ${watcher.id}: ${command}`,
          metadata: { source: "watch", watchID: watcher.id, lines: 20 },
          text: expect.stringContaining(
            "20 matching lines in 0.4s · first: Connection refused to 127.0.0.1:5432 (attempt 1)",
          ),
        },
      })
      expect(text).toContain("Connection refused to <n>.<n>.<n>.<n>:<n> (attempt <n>) ×20")
      expect(text).toContain("spool: ")

      // The command's later silence adds nothing, and every item stays queued.
      yield* Effect.sleep("700 millis")
      const after = yield* fixture.session.inbox(fixture.created.id)
      expect(after).toHaveLength(1)
      expect(after.every((item) => item.delivery === "queue")).toBe(true)
      expect(fixture.control.wakes).toEqual([fixture.created.id])
      expect((yield* fixture.watch.list(fixture.created.id))[0]).toMatchObject({
        state: "running",
        injections: 1,
        matched: 20,
      })
      yield* fixture.watch.stop(watcher.id)
    }),
  )

  it.live("honours the pattern and stop kills the command", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const command = "printf 'ignore this\\n'; printf 'ERROR boom\\n'; sleep 30"
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command,
        pattern: "ERROR",
        windowMs: 200,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })

      const queued = yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)
      expect(queued).toHaveLength(1)
      expect(queued[0].type === "synthetic" ? queued[0].payload.text : "").toContain(
        "1 matching line in 0.2s · first: ERROR boom",
      )

      const stopped = yield* fixture.watch.stop(watcher.id)
      expect(stopped).toMatchObject({ state: "stopped", reason: "stopped", injections: 1 })
      yield* until(fixture.shell.list(), (shells) => shells.every((info) => info.command !== command))
      yield* Effect.sleep("300 millis")
      expect(yield* fixture.session.inbox(fixture.created.id)).toHaveLength(1)
    }),
  )

  it.live("drains every terminal output page before matching the final line", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command:
          "node -e \"process.stdout.write('skip\\n'.repeat(40000)); process.stdout.write('final page line\\n')\"",
        pattern: "final page line",
        windowMs: 60_000,
        pollMs: 60_000,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })

      const queued = yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)
      expect(queued[0]).toMatchObject({
        payload: { metadata: { watchID: watcher.id, lines: 1 }, text: expect.stringContaining("final page line") },
      })
      expect(yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "stopped")).toMatchObject({
        injections: 1,
        matched: 1,
      })
    }),
  )

  it.live("does not inject an auto-paused batch after max runtime stops the watcher", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "node -e \"console.log('expired line'); setTimeout(() => {}, 500)\"",
        windowMs: 60_000,
        pollMs: 40,
        idleTimeoutMs: 1,
        maxRuntimeMs: 100,
      })

      const stopped = yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "stopped")
      expect(stopped).toMatchObject({ injections: 0, reason: "max runtime 0s reached" })
      expect(yield* fixture.session.inbox(fixture.created.id)).toHaveLength(0)
    }),
  )

  it.live("restarts an unexpected exit once, then stops and reports why", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "exit 3",
        pollMs: 40,
        restartBackoffMs: 100,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })

      const stopped = yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "stopped")
      expect(stopped).toMatchObject({ state: "stopped", restarts: 1 })
      expect(stopped?.reason).toContain("command exited with code 3")
      expect(stopped?.reason).toContain("restart failed")
      expect(yield* fixture.session.inbox(fixture.created.id)).toHaveLength(0)
    }),
  )

  it.live("pauses after the session stays idle and resumes on session activity", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "printf 'tick\\n'; sleep 30",
        windowMs: 150,
        pollMs: 40,
        idleTimeoutMs: 300,
        maxRuntimeMs: 0,
      })
      yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)

      const paused = yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "paused")
      expect(paused?.reason).toContain("session idle for 0s")

      // Any later session activity wakes the watcher again.
      yield* fixture.session.synthetic({ sessionID: fixture.created.id, text: "back to work", resume: false })
      yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "running")
      yield* fixture.watch.stop(watcher.id)
    }),
  )

  it.live("explicit resume of an idle-paused watcher restarts the idle clock", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "printf 'tick\\n'; sleep 30",
        windowMs: 150,
        pollMs: 40,
        idleTimeoutMs: 600,
        maxRuntimeMs: 0,
      })
      yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)
      yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "paused")

      const resumed = yield* fixture.watch.resume(watcher.id)
      expect(resumed).toMatchObject({ state: "running" })
      yield* Effect.sleep("300 millis")
      expect(yield* fixture.watch.get(watcher.id)).toMatchObject({ state: "running" })
      yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "paused")
      yield* fixture.watch.stop(watcher.id)
    }),
  )

  it.live("stops when the session is deleted", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "sleep 30",
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })

      yield* fixture.session.remove(fixture.created.id)
      const stopped = yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "stopped")
      expect(stopped?.reason).toBe("session ended")
    }),
  )

  it.live("stops after the injection budget and queues no further item", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "for i in $(seq 1 100); do printf 'tick %s\\n' \"$i\"; sleep 0.1; done",
        windowMs: 150,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
        maxInjections: 2,
      })

      const stopped = yield* until(fixture.watch.get(watcher.id), (info) => info?.state === "stopped")
      expect(stopped).toMatchObject({ injections: 2, reason: "injection budget 2 reached" })
      yield* Effect.sleep("400 millis")
      expect(yield* fixture.session.inbox(fixture.created.id)).toHaveLength(2)
    }),
  )

  it.live("starts the named workflow with the injected batch as its input", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      mkdirSync(path.join(fixture.tmp.path, ".supercode", "workflows"), { recursive: true })
      writeFileSync(
        path.join(fixture.tmp.path, ".supercode", "workflows", "react.ts"),
        'export default async (ctx) => "ok"',
      )
      const workflows = yield* Workflow.Service
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "printf 'deploy failed\\n'; sleep 30",
        windowMs: 150,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
        workflow: "react",
      })

      const info = yield* until(fixture.watch.get(watcher.id), (item) => (item?.workflowRuns ?? 0) >= 1)
      expect(info).toMatchObject({ workflow: "react", workflowRuns: 1, injections: 1 })
      const runs = yield* workflows.list({ sessionID: fixture.created.id })
      expect(runs).toHaveLength(1)
      expect(runs[0]).toMatchObject({ workflow: "react" })
      expect(runs[0].input).toContain("deploy failed")
      expect((yield* fixture.session.inbox(fixture.created.id))[0]).toMatchObject({ delivery: "queue" })
      yield* fixture.watch.stop(watcher.id)
    }),
  )

  it.live("skips the workflow while the session already runs one", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      mkdirSync(path.join(fixture.tmp.path, ".supercode", "workflows"), { recursive: true })
      writeFileSync(
        path.join(fixture.tmp.path, ".supercode", "workflows", "slow.ts"),
        'export default async (ctx) => { await new Promise((r) => setTimeout(r, 30000)); return "ok" }',
      )
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "printf 'one\\n'; sleep 0.5; printf 'two\\n'; sleep 30",
        windowMs: 100,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
        workflow: "slow",
      })
      yield* until(fixture.watch.get(watcher.id), (item) => (item?.injections ?? 0) >= 2)
      expect((yield* fixture.watch.get(watcher.id))?.workflowRuns).toBe(1)
      expect(yield* (yield* Workflow.Service).list({ sessionID: fixture.created.id })).toHaveLength(1)
      yield* fixture.watch.stop(watcher.id)
    }),
  )

  it.live("a watcher without a workflow starts none", () =>
    Effect.gen(function* () {
      const fixture = yield* setup
      const watcher = yield* fixture.watch.start({
        sessionID: fixture.created.id,
        command: "printf 'line\\n'; sleep 30",
        windowMs: 150,
        pollMs: 40,
        idleTimeoutMs: 0,
        maxRuntimeMs: 0,
      })
      yield* until(fixture.session.inbox(fixture.created.id), (items) => items.length >= 1)
      expect(yield* (yield* Workflow.Service).list({ sessionID: fixture.created.id })).toHaveLength(0)
      expect((yield* fixture.watch.get(watcher.id))?.workflowRuns).toBe(0)
      yield* fixture.watch.stop(watcher.id)
    }),
  )
})
