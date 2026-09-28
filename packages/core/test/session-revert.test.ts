import { $ } from "bun"
import { describe, expect } from "bun:test"
import fs from "fs/promises"
import path from "path"
import { Effect, Fiber } from "effect"
import { Agent } from "@supercode/core/agent"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Model } from "@supercode/core/model"
import { Plugin } from "@supercode/core/plugin"
import { Provider } from "@supercode/core/provider"
import { AbsolutePath, RelativePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionEvent } from "@supercode/core/session/event"
import { SessionExecution } from "@supercode/core/session/execution"
import { SessionInbox } from "@supercode/core/session/inbox"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionProjector } from "@supercode/core/session/projector"
import { Snapshot } from "@supercode/core/snapshot"
import { Money } from "@supercode/schema/money"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { Hash } from "@supercode/util/hash"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      SessionProjector.node,
      Session.node,
      LocationServiceMap.node,
      Global.node,
    ]),
    [
      Bus.node.replace(Bus.configured({ persist: true })),
      Global.node.replace(tempGlobalLayer),
      SessionExecution.node.replace(SessionExecution.noopLayer),
      offlineModels,
    ],
  ),
)

describe("Session.revert files", () => {
  it.live(
    "undoes and restores a file rename without losing either path",
    () =>
      Effect.gen(function* () {
        const tmp = yield* tmpdirScoped()
        const directory = path.join(tmp.path, "project")
        const original = path.join(directory, "old name.txt")
        const renamed = path.join(directory, "new name.txt")
        yield* Effect.promise(async () => {
          await fs.mkdir(directory)
          await Bun.write(original, "Preserve this content.\n")
          await Bun.write(path.join(directory, "unrelated.txt"), "Unrelated content.\n")
          await $`git init -q`.cwd(directory).quiet()
          await $`git -c core.fsmonitor=false add .`.cwd(directory).quiet()
        })

        const session = yield* Session.Service
        const database = yield* Database.Service
        const bus = yield* Bus.Service
        const created = yield* session.create({ location: { directory: AbsolutePath.make(directory) } })
        const prompt = yield* session.prompt({ sessionID: created.id, text: "Rename the file", resume: false })
        yield* SessionInbox.promote(database.db, bus, created.id, "steer")

        yield* Effect.gen(function* () {
          const plugins = yield* Plugin.Service
          yield* plugins.awaitActivation
          const snapshot = yield* Snapshot.Service
          const before = yield* snapshot.capture()
          if (!before) throw new Error("Initial snapshot missing")
          const assistantMessageID = SessionMessage.ID.create()
          yield* bus.publish(SessionEvent.Step.Started, {
            sessionID: created.id,
            assistantMessageID,
            agent: Agent.defaultID,
            model: { id: Model.ID.make("test-model"), providerID: Provider.ID.make("test-provider") },
            snapshot: before,
            started: 0,
          })
          yield* Effect.promise(() => fs.rename(original, renamed))
          const after = yield* snapshot.capture()
          if (!after) throw new Error("Renamed snapshot missing")
          yield* bus.publish(SessionEvent.Step.Ended, {
            sessionID: created.id,
            assistantMessageID,
            finish: "stop",
            cost: Money.USD.zero,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            snapshot: after,
            files: yield* snapshot.files({ from: before, to: after }),
          })

          yield* Effect.promise(() => Bun.write(path.join(directory, "unrelated.txt"), "Keep this later edit.\n"))
          const reverted = yield* session.revert.stage({ sessionID: created.id, messageID: prompt.id })
          expect({
            original: yield* Effect.promise(() => Bun.file(original).exists()),
            renamed: yield* Effect.promise(() => Bun.file(renamed).exists()),
          }).toEqual({ original: true, renamed: false })
          expect(yield* Effect.promise(() => Bun.file(original).text())).toBe("Preserve this content.\n")
          expect(reverted.files?.map((file) => [file.file, file.status])).toEqual([
            ["new name.txt", "deleted"],
            ["old name.txt", "added"],
          ])
          expect(yield* Effect.promise(() => Bun.file(path.join(directory, "unrelated.txt")).text())).toBe(
            "Keep this later edit.\n",
          )

          yield* session.revert.clear(created.id)
          expect(yield* Effect.promise(() => Bun.file(original).exists())).toBe(false)
          expect(yield* Effect.promise(() => Bun.file(renamed).text())).toBe("Preserve this content.\n")
          expect(yield* Effect.promise(() => Bun.file(path.join(directory, "unrelated.txt")).text())).toBe(
            "Keep this later edit.\n",
          )
          expect((yield* session.get(created.id)).revert).toBeUndefined()
        }).pipe(Effect.provide(LocationServiceMap.Service.get(created.location)))
      }),
    // Real Location/plugin startup and Git snapshots can exceed five seconds under CI load.
    { timeout: 15_000 },
  )

  it.live(
    "keeps files changed after the turn and reports them as conflicts",
    () =>
      withTurn(
        { "shared.txt": "Before.\n", "own.txt": "Before.\n", "cache.txt": "Before.\n" },
        (directory) =>
          Promise.all([
            Bun.write(path.join(directory, "shared.txt"), "Turn edit.\n"),
            Bun.write(path.join(directory, "own.txt"), "Turn edit.\n"),
            fs.rm(path.join(directory, "cache.txt")),
          ]),
        Effect.fnUntraced(function* (turn) {
          // Another session edits a file the turn changed, and the user regenerates the file the turn deleted as an
          // ignored file, which no capture records.
          yield* Effect.promise(async () => {
            await Bun.write(path.join(turn.directory, "shared.txt"), "Other session edit.\n")
            await Bun.write(path.join(turn.directory, ".gitignore"), "cache.txt\n")
            await Bun.write(path.join(turn.directory, "cache.txt"), "Regenerated.\n")
          })

          const reverted = yield* turn.session.revert.stage({ sessionID: turn.sessionID, messageID: turn.boundary })

          expect(yield* turn.read("own.txt")).toBe("Before.\n")
          expect(yield* turn.read("shared.txt")).toBe("Other session edit.\n")
          expect(yield* turn.read("cache.txt")).toBe("Regenerated.\n")
          expect(reverted.conflicts).toEqual([RelativePath.make("cache.txt"), RelativePath.make("shared.txt")])
          expect(reverted.files?.map((file) => file.file)).toEqual(["own.txt"])

          yield* turn.session.revert.clear(turn.sessionID)
          expect(yield* turn.read("own.txt")).toBe("Turn edit.\n")
          expect(yield* turn.read("shared.txt")).toBe("Other session edit.\n")
          expect(yield* turn.read("cache.txt")).toBe("Regenerated.\n")
        }),
      ),
    { timeout: 15_000 },
  )

  it.live(
    "redo keeps a file edited after the undo",
    () =>
      withTurn(
        { "notes.txt": "Before.\n", "other.txt": "Before.\n" },
        (directory) =>
          Promise.all([
            Bun.write(path.join(directory, "notes.txt"), "Turn edit.\n"),
            Bun.write(path.join(directory, "other.txt"), "Turn edit.\n"),
          ]),
        Effect.fnUntraced(function* (turn) {
          yield* turn.session.revert.stage({ sessionID: turn.sessionID, messageID: turn.boundary })
          expect(yield* turn.read("notes.txt")).toBe("Before.\n")
          yield* Effect.promise(() => Bun.write(path.join(turn.directory, "notes.txt"), "Edited after undo.\n"))

          yield* turn.session.revert.clear(turn.sessionID)

          expect(yield* turn.read("notes.txt")).toBe("Edited after undo.\n")
          expect(yield* turn.read("other.txt")).toBe("Turn edit.\n")
          expect((yield* turn.session.get(turn.sessionID)).revert).toBeUndefined()
        }),
      ),
    { timeout: 15_000 },
  )

  it.live(
    "rejects an unknown boundary before capturing the worktree",
    () =>
      Effect.gen(function* () {
        const tmp = yield* tmpdirScoped()
        const directory = path.join(tmp.path, "project")
        yield* Effect.promise(async () => {
          await fs.mkdir(directory)
          await Bun.write(path.join(directory, "tracked.txt"), "Tracked.\n")
          await $`git init -q`.cwd(directory).quiet()
        })
        const session = yield* Session.Service
        const global = yield* Global.Service
        const created = yield* session.create({ location: { directory: AbsolutePath.make(directory) } })

        const error = yield* session.revert
          .stage({ sessionID: created.id, messageID: SessionMessage.ID.create() })
          .pipe(Effect.flip)

        expect(error._tag).toBe("Session.MessageNotFoundError")
        // The snapshot store is created by the first capture of this worktree.
        const store = path.join(
          global.data,
          "snapshot",
          created.projectID,
          Hash.fast(yield* Effect.promise(() => fs.realpath(directory))),
        )
        expect(
          yield* Effect.promise(() =>
            fs.stat(store).then(
              () => true,
              () => false,
            ),
          ),
        ).toBe(false)
      }),
    { timeout: 15_000 },
  )

  it.live(
    "refuses to restore files when the worktree checkpoint cannot be captured",
    () =>
      Effect.gen(function* () {
        const tmp = yield* tmpdirScoped()
        const directory = path.join(tmp.path, "project")
        const created = path.join(directory, "created.txt")
        yield* Effect.promise(async () => {
          await fs.mkdir(directory)
          await Bun.write(path.join(directory, "tracked.txt"), "Tracked.\n")
          await $`git init -q`.cwd(directory).quiet()
        })
        const session = yield* Session.Service
        const database = yield* Database.Service
        const bus = yield* Bus.Service
        const global = yield* Global.Service
        const info = yield* session.create({ location: { directory: AbsolutePath.make(directory) } })
        const prompt = yield* session.prompt({ sessionID: info.id, text: "Create a file", resume: false })
        yield* SessionInbox.promote(database.db, bus, info.id, "steer")

        yield* Effect.gen(function* () {
          const plugins = yield* Plugin.Service
          yield* plugins.awaitActivation
          yield* recordStep(info.id, () => Bun.write(created, "Created by the turn.\n"))
          // A crashed git left the private snapshot index locked, so every capture now fails.
          const store = path.join(
            global.data,
            "snapshot",
            info.projectID,
            Hash.fast(yield* Effect.promise(() => fs.realpath(directory))),
          )
          yield* Effect.promise(async () => {
            await Bun.write(path.join(store, "index.lock"), "")
            await Bun.write(path.join(directory, "tracked.txt"), "Edited after the turn.\n")
          })

          const error = yield* session.revert.stage({ sessionID: info.id, messageID: prompt.id }).pipe(Effect.flip)

          expect(error._tag).toBe("Snapshot.Error")
          expect(yield* Effect.promise(() => Bun.file(created).text())).toBe("Created by the turn.\n")
          expect((yield* session.get(info.id)).revert).toBeUndefined()
        }).pipe(Effect.provide(LocationServiceMap.Service.get(info.location)))
      }),
    { timeout: 15_000 },
  )

  it.live(
    "serializes an undo issued while another undo is restoring files",
    () =>
      Effect.gen(function* () {
        const tmp = yield* tmpdirScoped()
        const directory = path.join(tmp.path, "project")
        // Enough files that the first restore is still running when the second undo arrives.
        const files = Array.from({ length: 120 }, (_, index) => `file-${index}.txt`)
        yield* Effect.promise(async () => {
          await fs.mkdir(directory)
          await Promise.all(files.map((file) => Bun.write(path.join(directory, file), "before\n")))
          await $`git init -q`.cwd(directory).quiet()
          await $`git -c core.fsmonitor=false add .`.cwd(directory).quiet()
        })

        const session = yield* Session.Service
        const database = yield* Database.Service
        const bus = yield* Bus.Service
        const created = yield* session.create({ location: { directory: AbsolutePath.make(directory) } })
        const prompt = yield* session.prompt({ sessionID: created.id, text: "Edit every file", resume: false })
        yield* SessionInbox.promote(database.db, bus, created.id, "steer")

        yield* Effect.gen(function* () {
          const plugins = yield* Plugin.Service
          yield* plugins.awaitActivation
          yield* recordStep(created.id, () =>
            Promise.all(files.map((file) => Bun.write(path.join(directory, file), "after\n"))),
          )
          const read = (file: string) => Effect.promise(() => Bun.file(path.join(directory, file)).text())

          const first = yield* session.revert
            .stage({ sessionID: created.id, messageID: prompt.id })
            .pipe(Effect.forkChild({ startImmediately: true }))
          yield* Effect.promise(async () => {
            while (
              !(await Promise.all(files.map((file) => Bun.file(path.join(directory, file)).text()))).includes(
                "before\n",
              )
            )
              await Bun.sleep(2)
          })
          const second = yield* session.revert.stage({ sessionID: created.id, messageID: prompt.id })
          yield* Fiber.join(first)

          expect(second.files).toHaveLength(files.length)
          expect((yield* session.get(created.id)).revert?.files).toHaveLength(files.length)
          expect(yield* read(files[0])).toBe("before\n")

          yield* session.revert.clear(created.id)
          expect(yield* Effect.forEach(files, read)).toEqual(files.map(() => "after\n"))
        }).pipe(Effect.provide(LocationServiceMap.Service.get(created.location)))
      }),
    { timeout: 30_000 },
  )
})

/** Runs `body` in the Location of a fresh Git project whose one prompt was answered by a step running `change`. */
const withTurn = <A, E>(
  files: Record<string, string>,
  change: (directory: string) => Promise<unknown>,
  body: (turn: {
    readonly directory: string
    readonly session: Session.Interface
    readonly sessionID: Session.ID
    readonly boundary: SessionMessage.ID
    readonly read: (file: string) => Effect.Effect<string>
  }) => Effect.Effect<A, E, Snapshot.Service>,
) =>
  Effect.gen(function* () {
    const tmp = yield* tmpdirScoped()
    const directory = path.join(tmp.path, "project")
    yield* Effect.promise(async () => {
      await fs.mkdir(directory)
      await Promise.all(Object.entries(files).map(([file, text]) => Bun.write(path.join(directory, file), text)))
      await $`git init -q`.cwd(directory).quiet()
      await $`git -c core.fsmonitor=false add .`.cwd(directory).quiet()
    })
    const session = yield* Session.Service
    const database = yield* Database.Service
    const bus = yield* Bus.Service
    const created = yield* session.create({ location: { directory: AbsolutePath.make(directory) } })
    const prompt = yield* session.prompt({ sessionID: created.id, text: "Change files", resume: false })
    yield* SessionInbox.promote(database.db, bus, created.id, "steer")
    return yield* Effect.gen(function* () {
      const plugins = yield* Plugin.Service
      yield* plugins.awaitActivation
      yield* recordStep(created.id, () => change(directory))
      return yield* body({
        directory,
        session,
        sessionID: created.id,
        boundary: prompt.id,
        read: (file) => Effect.promise(() => Bun.file(path.join(directory, file)).text()),
      })
    }).pipe(Effect.provide(LocationServiceMap.Service.get(created.location)))
  })

/** Records one assistant step whose checkpoint captures the worktree before and after `change`. */
const recordStep = Effect.fnUntraced(function* (sessionID: Session.ID, change: () => Promise<unknown>) {
  const bus = yield* Bus.Service
  const snapshot = yield* Snapshot.Service
  const before = yield* snapshot.capture()
  if (!before) throw new Error("Initial snapshot missing")
  const assistantMessageID = SessionMessage.ID.create()
  yield* bus.publish(SessionEvent.Step.Started, {
    sessionID,
    assistantMessageID,
    agent: Agent.defaultID,
    model: { id: Model.ID.make("test-model"), providerID: Provider.ID.make("test-provider") },
    snapshot: before,
    started: 0,
  })
  yield* Effect.promise(change)
  const after = yield* snapshot.capture()
  if (!after) throw new Error("Final snapshot missing")
  yield* bus.publish(SessionEvent.Step.Ended, {
    sessionID,
    assistantMessageID,
    finish: "stop",
    cost: Money.USD.zero,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    snapshot: after,
    files: yield* snapshot.files({ from: before, to: after }),
  })
  return assistantMessageID
})
