import fs from "node:fs/promises"
import path from "node:path"
import { describe, expect } from "bun:test"
import { Effect, Schedule } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { sql } from "drizzle-orm"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { HarnessContainedProcess } from "@supercode/core/harness/contained-process"
import { HarnessController } from "@supercode/core/harness/controller"
import { HarnessGuardian } from "@supercode/core/harness/guardian"
import { HarnessProjector } from "@supercode/core/harness/projector"
import { HarnessStore } from "@supercode/core/harness/store"
import { ProjectTable } from "@supercode/core/project/sql"
import { Harness } from "@supercode/schema/harness"
import { Project } from "@supercode/schema/project"
import { AbsolutePath } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { recordingEnvironmentLayer } from "./fixture/environment"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, HarnessProjector.node, HarnessStore.node]), [
    Bus.node.replace(Bus.configured({ persist: false })),
  ]),
)

const sessionID = SessionID.make("ses_harness_owned_process_integration")
const runID = Harness.RunID.make("hrun_harness_owned_process_integration")

const prepare = Effect.fn("HarnessOwnedProcessIntegration.prepare")(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
    .run()
  yield* db.run(sql`
    INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
    VALUES (${sessionID}, ${Project.ID.global}, 'harness-owned-process-integration', '/project', 'test', 0, 0)
  `)
})

const waitFor = <Value>(effect: Effect.Effect<Value>, predicate: (value: Value) => boolean, message: string) =>
  effect.pipe(
    Effect.flatMap((value) => (predicate(value) ? Effect.succeed(value) : Effect.fail(new Error(message)))),
    Effect.retry({ times: 100, schedule: Schedule.spaced("20 millis") }),
  )

const waitForFile = (file: string) =>
  Effect.tryPromise(() => fs.readFile(file, "utf8")).pipe(
    Effect.retry({ times: 100, schedule: Schedule.spaced("20 millis") }),
  )

const waitForExit = (pid: number) =>
  Effect.gen(function* () {
    const alive = yield* Effect.try(() => process.kill(pid, 0)).pipe(Effect.isSuccess)
    if (alive) return yield* Effect.fail(new Error(`Process ${pid} is still alive.`))
  }).pipe(Effect.retry({ times: 100, schedule: Schedule.spaced("20 millis") }))

describe("HarnessController owned-process integration", () => {
  it.live("contains the real provider process while projecting durable interrupt and replay state", () => {
    const spawns: ChildProcess.Command[] = []
    return Effect.gen(function* () {
      yield* prepare()
      const directory = yield* tmpdirScoped("supercode-harness-owned-process-")
      const readyFile = path.join(directory.path, "ready")
      const descendantFile = path.join(directory.path, "descendant")
      const environmentFile = path.join(directory.path, "environment.json")
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      const inherited = process.env.SUPERCODE_HARNESS_INTEGRATION_SECRET
      process.env.SUPERCODE_HARNESS_INTEGRATION_SECRET = "must-not-reach-provider"
      yield* Effect.addFinalizer(() =>
        Effect.sync(() => {
          if (inherited === undefined) delete process.env.SUPERCODE_HARNESS_INTEGRATION_SECRET
          else process.env.SUPERCODE_HARNESS_INTEGRATION_SECRET = inherited
        }),
      )
      const unrelated = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 60_000)"], {
        stdin: "ignore",
        stdout: "ignore",
        stderr: "ignore",
      })
      yield* Effect.addFinalizer(() =>
        Effect.promise(async () => {
          unrelated.kill()
          await unrelated.exited
        }),
      )

      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: "claude" })
      const command = () =>
        Effect.succeed({
          executable: process.execPath,
          args: [
            path.join(import.meta.dir, "fixture", "harness-controlled-provider.ts"),
            readyFile,
            descendantFile,
            environmentFile,
          ],
          cwd: directory.path,
          environment: { HARNESS_CONTROLLED_SETTING: "server-owned" },
        } satisfies HarnessContainedProcess.Command)
      const controller = yield* HarnessController.make({
        store,
        events: { publish: (definition, data) => bus.publish(definition, data).pipe(Effect.asVoid) },
        command,
      })

      yield* controller.run({ sessionID, id: runID, text: "Run the controlled provider" })
      yield* waitForFile(readyFile)
      const running = yield* waitFor(
        store.get(sessionID),
        (snapshot) =>
          snapshot?.run?.dispatch === "acknowledged" &&
          snapshot.conversation?.provider === "claude" &&
          snapshot.transcript.some((entry) => entry.text === "controlled output"),
        "The controlled provider did not reach an acknowledged running state.",
      )
      const descendantPID = Number(yield* waitForFile(descendantFile))
      const environment = yield* Effect.tryPromise(
        () => Bun.file(environmentFile).json() as Promise<Record<string, string>>,
      )

      expect(running).toMatchObject({
        lifecycle: "running",
        conversation: { provider: "claude" },
        run: { id: runID, dispatch: "acknowledged" },
        transcript: [{ runID, ordinal: 0, kind: "output", text: "controlled output" }],
      })
      expect(environment).toEqual({ configured: "server-owned" })
      expect(spawns).toHaveLength(1)
      const spawned = spawns[0]
      if (!spawned || !ChildProcess.isStandardCommand(spawned))
        return yield* Effect.die(new Error("Expected a process command."))
      expect(spawned.command).toBe(process.execPath)
      expect(spawned.args).toEqual(HarnessGuardian.args)
      expect(spawned.options.extendEnv).toBe(false)
      expect(spawned.options.env).toMatchObject({ BUN_BE_BUN: "1" })
      expect(spawned.options.env).not.toHaveProperty("HARNESS_CONTROLLED_SETTING")
      expect(spawned.options.env).not.toHaveProperty("SUPERCODE_HARNESS_INTEGRATION_SECRET")

      expect(yield* controller.interrupt(sessionID)).toBeTrue()
      const settled = yield* waitFor(
        store.get(sessionID),
        (snapshot) => snapshot?.lifecycle === "settled" && snapshot.run?.status === "interrupted",
        "The interrupted provider launch did not settle.",
      )
      yield* waitForExit(descendantPID)

      expect(process.kill(unrelated.pid, 0)).toBeTrue()
      expect(settled).toMatchObject({
        lifecycle: "settled",
        freshness: "fresh",
        conversation: { provider: "claude" },
        launch: { provider: "claude", status: "ended", reason: "interrupted" },
        run: { id: runID, dispatch: "acknowledged", status: "interrupted" },
      })
      const replay = yield* store.read({ sessionID })
      expect(replay).toMatchObject({ snapshot: settled, expired: false })
      expect(replay?.log.map((entry) => entry.event.type)).toEqual([
        Harness.Event.Bound.type,
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Run.DispatchIntended.type,
        Harness.Event.Run.DispatchAcknowledged.type,
        Harness.Event.Conversation.Identified.type,
        Harness.Event.Transcript.Appended.type,
        Harness.Event.Run.Terminalized.type,
        Harness.Event.Launch.Ended.type,
      ])

      const restarted = yield* HarnessController.make({
        store,
        events: { publish: (definition, data) => bus.publish(definition, data).pipe(Effect.asVoid) },
        command,
      })
      if (!settled?.run) return yield* Effect.die(new Error("Expected the interrupted run to remain durable."))
      expect(yield* restarted.run({ sessionID, id: runID, text: "Run the controlled provider" })).toEqual(settled.run)
      expect(spawns).toHaveLength(1)
    }).pipe(Effect.provide(recordingEnvironmentLayer(spawns)))
  })
})
