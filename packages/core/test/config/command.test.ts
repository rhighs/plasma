import fs from "fs/promises"
import path from "path"
import { describe, expect } from "bun:test"
import { DateTime, Deferred, Effect, Fiber, Layer, Option, PubSub, Schema, Stream } from "effect"
import { advance, drain } from "../lib/clock"
import { Directory, Document, Event, Info } from "@supercode/schema/config"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { Job } from "@supercode/core/job"
import { Agent } from "@supercode/core/agent"
import { SessionInbox } from "@supercode/schema/session-inbox"
import { SessionMessage } from "@supercode/schema/session-message"
import { Command } from "@supercode/core/command"
import { Config } from "@supercode/core/config"
import { ConfigCommandPlugin } from "@supercode/core/config/plugin/command"
import { TaskRunner } from "@supercode/core/task/runner"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { FSUtil } from "@supercode/util/fs-util"
import { Bus } from "@supercode/core/bus"
import { Credential } from "@supercode/core/credential"
import { WellKnown } from "@supercode/core/wellknown"
import { Global } from "@supercode/util/global"
import { AppProcess } from "@supercode/util/process"
import { Location } from "@supercode/core/location"
import { Mcp } from "@supercode/core/mcp/index"
import { AbsolutePath } from "@supercode/core/schema"
import { ShellSelect } from "@supercode/core/shell/select"
import { Watcher } from "@supercode/core/filesystem/watcher"
import { emptyCredentialNode, emptyWellknownNode } from "../fixture/config-nodes"
import { emptyConfigLayer, emptyMcpLayer, testLocationLayer } from "../fixture/mcp"
import { location } from "../fixture/location"
import { tmpdir } from "../fixture/tmpdir"
import { tempGlobalLayer } from "../fixture/global"
import { offlineModels } from "../fixture/models"
import { testEffect } from "../lib/effect"
import { host } from "../plugin/host"

const shellLayer = Layer.succeed(
  ShellSelect.Service,
  ShellSelect.Service.of({
    resolve: () => Effect.succeed("sh"),
    transform: () => Effect.die("unused shell.transform"),
    reload: () => Effect.die("unused shell.reload"),
  }),
)

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Command.node,
      Bus.node,
      FSUtil.node,
      AppProcess.node,
      Location.node,
      ShellSelect.node,
      Session.node,
      Job.node,
      Agent.node,
      TaskRunner.node,
      Global.node,
      Watcher.node,
    ]),
    [
      Mcp.node.replace(emptyMcpLayer),
      Watcher.node.replace(Watcher.testLayer),
      Config.node.replace(emptyConfigLayer),
      Location.node.replace(testLocationLayer),
      ShellSelect.node.replace(shellLayer),
      Global.node.replace(tempGlobalLayer),
      SessionExecution.node.replace(SessionExecution.noopLayer),
      offlineModels,
    ],
  ),
)
const decode = Schema.decodeUnknownSync(Info)

describe("ConfigCommandPlugin.Plugin", () => {
  for (const item of [
    ...["$&", "$$", "$`", "$'"].flatMap((input) => [
      { template: "Explain $ARGUMENTS.", input, expected: `Explain ${input}.` },
      { template: "Explain $1.", input: `"${input}"`, expected: `Explain ${input}.` },
      { template: "Explain.", input, expected: `Explain.\n\n${input}` },
    ]),
    ...["abc", "", "alpha beta", '"alpha beta"', "$1", "$<name>"].map((input) => ({
      template: "Explain $ARGUMENTS.",
      input,
      expected: `Explain ${input}.`,
    })),
    {
      template: "First $1. Rest $2.",
      input: '"alpha beta" gamma delta',
      expected: "First alpha beta. Rest gamma delta.",
    },
    { template: "$ARGUMENTS / $ARGUMENTS", input: "$& $$", expected: "$& $$ / $& $$" },
  ]) {
    it.live(`interpolates ${JSON.stringify(item.template)} with literal input ${JSON.stringify(item.input)}`, () =>
      Effect.gen(function* () {
        const command = yield* Command.Service
        const prompts: { text: string; delivery?: string }[] = []
        yield* ConfigCommandPlugin.Plugin.effect(
          host({
            command: {
              list: () => Effect.die(new Error("unused command.list")),
              transform: command.transform,
              reload: command.reload,
            },
            session: {
              prompt: (input) =>
                Effect.sync(() => {
                  prompts.push({ text: input.text, delivery: input.delivery })
                  return SessionInbox.User.make({
                    id: SessionMessage.ID.make("msg_test"),
                    sessionID: input.sessionID,
                    time: { created: DateTime.makeUnsafe(0) },
                    type: "user",
                    payload: { text: input.text },
                    delivery: input.delivery ?? "steer",
                  })
                }),
            },
          }),
        ).pipe(
          Effect.provide(
            Config.testLayer([
              new Document({
                type: "document",
                info: decode({ commands: { explain: { template: item.template } } }),
              }),
            ]),
          ),
        )
        yield* command.execute({
          name: "explain",
          invocation: {
            sessionID: Session.ID.make("ses_test"),
            prompt: { text: item.input },
            delivery: "queue",
          },
        })
        expect(prompts).toEqual([{ text: item.expected, delivery: "queue" }])
      }),
    )
  }

  it.live("loads inline and file-based commands in config order", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(tmp.path, "commands", "nested"), { recursive: true })
            await fs.writeFile(
              path.join(tmp.path, "commands", "review.md"),
              `---
description: File review
agent: reviewer
model: anthropic/claude#high
subtask: true
---
Review files`,
            )
            await fs.writeFile(path.join(tmp.path, "commands", "nested", "docs.md"), "Write docs")
            await fs.writeFile(path.join(tmp.path, "commands", "empty.md"), "")
          })

          const command = yield* Command.Service
          const bus = yield* Bus.Service
          const update = yield* bus.publish(Event.Updated, {})
          const updates = yield* PubSub.unbounded<typeof update>()
          const prompts: { text: string; files?: readonly { readonly uri: string }[]; delivery?: string }[] = []
          yield* ConfigCommandPlugin.Plugin.effect(
            host({
              command: {
                list: () => Effect.die("unused command.list"),
                transform: command.transform,
                reload: command.reload,
              },
              event: { subscribe: () => Stream.fromPubSub(updates) },
              session: {
                prompt: (input) =>
                  Effect.sync(() => {
                    prompts.push({ text: input.text, files: input.files, delivery: input.delivery })
                    return SessionInbox.User.make({
                      id: SessionMessage.ID.make("msg_test"),
                      sessionID: input.sessionID,
                      time: { created: DateTime.makeUnsafe(0) },
                      type: "user",
                      payload: { text: input.text },
                      delivery: input.delivery ?? "steer",
                    })
                  }),
              },
            }),
          ).pipe(
            Effect.provide(
              Config.testLayer([
                new Document({
                  type: "document",
                  info: decode({ commands: { review: { template: "Inline review" } } }),
                }),
                new Directory({ type: "directory", path: AbsolutePath.make(tmp.path) }),
              ]),
            ),
          )

          expect(yield* command.list()).toEqual([
            Command.Info.make({
              name: "review",
              description: "File review",
            }),
            Command.Info.make({ name: "empty" }),
            Command.Info.make({ name: "nested/docs" }),
          ])
          yield* command.execute({
            name: "nested/docs",
            invocation: {
              sessionID: Session.ID.make("ses_test"),
              prompt: { text: "details", files: [{ uri: "file:///tmp/context.md" }] },
              delivery: "queue",
            },
          })
          expect(prompts).toEqual([
            {
              text: "Write docs\n\ndetails",
              files: [{ uri: "file:///tmp/context.md" }],
              delivery: "queue",
            },
          ])

          yield* Effect.promise(() =>
            fs.writeFile(path.join(tmp.path, "commands", "review.md"), markdown("Review again", "Review again")),
          )
          yield* Effect.sleep("10 millis")
          yield* PubSub.publish(updates, update)
          for (let attempt = 0; attempt < 100; attempt++) {
            if ((yield* command.get("review"))?.description === "Review again") break
            yield* Effect.sleep("10 millis")
          }
          expect((yield* command.get("review"))?.description).toBe("Review again")
          yield* command.execute({
            name: "review",
            invocation: {
              sessionID: Session.ID.make("ses_test"),
              prompt: { text: "latest" },
              delivery: "steer",
            },
          })
          expect(prompts.at(-1)?.text).toBe("Review again\n\nlatest")
        }),
      ),
    ),
  )

  for (const testCase of sourceCases()) {
    it.effect(`rebuilds commands when a source file is ${testCase.name}`, () =>
      Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
        Effect.flatMap((tmp) =>
          Effect.gen(function* () {
            const directory = path.join(tmp.path, "commands")
            yield* Effect.promise(() => fs.mkdir(directory, { recursive: true }))
            yield* testCase.prepare(directory)

            const command = yield* Command.Service
            const bus = yield* Bus.Service
            const configTest = yield* Config.Test
            yield* ConfigCommandPlugin.Plugin.effect(
              host({
                command: {
                  list: () => Effect.die("unused command.list"),
                  transform: command.transform,
                  reload: command.reload,
                },
              }),
            )

            // Verify inside the subscription so the update event is a read barrier:
            // committed state must be visible at event delivery time.
            let received = 0
            const changed = yield* bus.subscribe(Command.Event.Updated).pipe(
              Stream.take(1),
              Stream.tap(() => Effect.sync(() => received++)),
              Stream.mapEffect(() => testCase.verify(command)),
              Stream.runDrain,
              Effect.forkScoped({ startImmediately: true }),
            )
            yield* Effect.yieldNow

            const updates = yield* testCase.mutate(directory)
            yield* Effect.forEach(updates, (update) => configTest.emitChange(update), { discard: true })
            yield* advance(() => received === 1)
            yield* Fiber.join(changed)
          }).pipe(Effect.provide(Config.testLayer([directoryEntry(tmp.path)]))),
        ),
      ),
    )
  }

  it.effect("coalesces updates inside the debounce window into one rebuild", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const directory = path.join(tmp.path, "commands")
          yield* Effect.promise(() => fs.mkdir(directory, { recursive: true }))

          const command = yield* Command.Service
          const configTest = yield* Config.Test
          let reloads = 0
          yield* ConfigCommandPlugin.Plugin.effect(
            host({
              command: {
                list: () => Effect.die("unused command.list"),
                transform: command.transform,
                reload: () => command.reload().pipe(Effect.tap(() => Effect.sync(() => reloads++))),
              },
            }),
          )
          yield* Effect.yieldNow
          yield* Effect.promise(() => fs.writeFile(path.join(directory, "review.md"), "Review once"))
          yield* configTest.emitChange({ type: "create", path: path.join(directory, "review.md") })
          yield* configTest.emitChange({ type: "update", path: path.join(directory, "review.md") })
          yield* configTest.emitChange({ type: "update", path: path.join(directory, "review.md") })
          yield* advance(() => reloads >= 1)
          expect(reloads).toBe(1)

          yield* Effect.promise(() =>
            fs.writeFile(path.join(directory, "review.md"), markdown("Review twice", "Review twice")),
          )
          yield* configTest.emitChange({ type: "update", path: path.join(directory, "review.md") })
          yield* advance(() => reloads >= 2)
          expect(reloads).toBe(2)
          expect((yield* command.get("review"))?.description).toBe("Review twice")
        }).pipe(Effect.provide(Config.testLayer([directoryEntry(tmp.path)]))),
      ),
    ),
  )

  it.effect("rebuilds on a config update published immediately after startup", () =>
    Effect.gen(function* () {
      const command = yield* Command.Service
      const bus = yield* Bus.Service
      let reloads = 0
      // No directory entries, so startup has no filesystem hop that could hide a late subscription.
      yield* ConfigCommandPlugin.Plugin.effect(
        host({
          command: {
            list: () => Effect.die("unused command.list"),
            transform: command.transform,
            reload: () => command.reload().pipe(Effect.tap(() => Effect.sync(() => reloads++))),
          },
          event: { subscribe: () => bus.subscribe(Event.Updated) },
        }),
      )

      // Published in the same fiber step as startup: the subscription must
      // already be open when the plugin effect returns.
      yield* bus.publish(Event.Updated, {})
      yield* advance(() => reloads >= 1)
      expect(reloads).toBe(1)
    }).pipe(Effect.provide(Config.testLayer([]))),
  )

  it.effect("ignores updates outside command source directories", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const directory = path.join(tmp.path, "commands")
          yield* Effect.promise(() => fs.mkdir(directory, { recursive: true }))

          const command = yield* Command.Service
          const configTest = yield* Config.Test
          let reloads = 0
          yield* ConfigCommandPlugin.Plugin.effect(
            host({
              command: {
                list: () => Effect.die("unused command.list"),
                transform: command.transform,
                reload: () => command.reload().pipe(Effect.tap(() => Effect.sync(() => reloads++))),
              },
            }),
          )

          yield* configTest.emitChange({ type: "create", path: path.join(tmp.path, "notes", "todo.md") })
          yield* configTest.emitChange({ type: "update", path: path.join(tmp.path, "supercode.json") })
          yield* drain
          expect(reloads).toBe(0)

          // The feed stays live after unrelated updates.
          yield* Effect.promise(() =>
            fs.writeFile(path.join(directory, "review.md"), markdown("Review related", "Review related")),
          )
          yield* configTest.emitChange({ type: "create", path: path.join(directory, "review.md") })
          yield* advance(() => reloads >= 1)
          expect((yield* command.get("review"))?.description).toBe("Review related")
        }).pipe(Effect.provide(Config.testLayer([directoryEntry(tmp.path)]))),
      ),
    ),
  )
})

const describeNative = Watcher.hasNativeBinding() && !process.env.CI ? describe : describe.skip

// End-to-end proof for #37429: a real file edit reaches the command registry
// through the native watcher, Config's watch topology, the source filter, and
// the debounced reload — no mocked change feed.
describeNative("ConfigCommandPlugin native watcher", () => {
  it.live("reloads commands from real file edits", () =>
    Effect.gen(function* () {
      const fs = yield* FSUtil.Service
      // Watcher events report real paths, so resolve the tempdir symlink up front.
      const tmp = yield* fs
        .makeTempDirectoryScoped({ prefix: "supercode-core-test-" })
        .pipe(Effect.flatMap(fs.realPath))
      const global = path.join(tmp, "global")
      yield* fs.makeDirectory(path.join(global, "commands"), { recursive: true })
      yield* fs.makeDirectory(path.join(tmp, "project"))
      yield* Effect.gen(function* () {
        const command = yield* Command.Service
        const config = yield* Config.Service
        const bus = yield* Bus.Service
        yield* ConfigCommandPlugin.Plugin.effect(
          host({
            command: {
              list: () => Effect.die("unused command.list"),
              transform: command.transform,
              reload: command.reload,
            },
          }),
        )
        yield* watchReady(config, global)

        const created = yield* nextCommandUpdate(bus)
        yield* fs.writeFileString(
          path.join(global, "commands", "review.md"),
          markdown("Review native", "Review native"),
        )
        yield* Fiber.join(created).pipe(Effect.timeout("10 seconds"))
        expect((yield* command.get("review"))?.description).toBe("Review native")

        const updated = yield* nextCommandUpdate(bus)
        yield* fs.writeFileString(
          path.join(global, "commands", "review.md"),
          markdown("Review native again", "Review native again"),
        )
        yield* Fiber.join(updated).pipe(Effect.timeout("10 seconds"))
        expect((yield* command.get("review"))?.description).toBe("Review native again")
      }).pipe(
        Effect.provide(
          AppNodeBuilder.build(
            LayerNode.group([
              Command.node,
              Config.node,
              Bus.node,
              FSUtil.node,
              AppProcess.node,
              Global.node,
              Location.node,
              ShellSelect.node,
              Session.node,
              Job.node,
              Agent.node,
              TaskRunner.node,
              Watcher.node,
            ]),
            [
              Location.node.replace(
                Layer.succeed(
                  Location.Service,
                  Location.Service.of(location({ directory: AbsolutePath.make(path.join(tmp, "project")) })),
                ),
              ),
              Global.node.replace(Global.layerWith({ config: global, home: path.join(global, "home") })),
              ShellSelect.node.replace(shellLayer),
              Credential.node.replace(emptyCredentialNode),
              WellKnown.node.replace(emptyWellknownNode),
            ],
          ),
        ),
      )
    }),
  )
})

describe("ConfigCommandPlugin compatibility roots", () => {
  for (const claude of [false, true])
    it.live(`loads opencode and ${claude ? "claude" : "no claude"} commands by scope`, () =>
      Effect.gen(function* () {
        const fs = yield* FSUtil.Service
        const tmp = yield* fs
          .makeTempDirectoryScoped({ prefix: "supercode-core-test-" })
          .pipe(Effect.flatMap(fs.realPath))
        const global = path.join(tmp, "global")
        const home = path.join(global, "home")
        const project = path.join(tmp, "project")
        const plugin = path.join(tmp, "plugins", "kit")
        yield* Effect.promise(async () => {
          await Bun.write(path.join(tmp, "opencode", "command", "og.md"), markdown("opencode global", "og"))
          await Bun.write(path.join(global, "commands", "shared.md"), markdown("supercode global", "shared"))
          await Bun.write(path.join(project, ".opencode", "commands", "shared.md"), markdown("opencode project", "s"))
          await Bun.write(
            path.join(home, ".claude", "commands", "cc.md"),
            "---\ndescription: claude\nmodel: sonnet\nallowed-tools: Bash(git:*)\nargument-hint: [x]\n---\ncc $ARGUMENTS",
          )
          await Bun.write(path.join(plugin, "commands", "pc.md"), markdown("plugin", "pc"))
          await Bun.write(
            path.join(home, ".claude", "plugins", "installed_plugins.json"),
            JSON.stringify({ version: 2, plugins: { "kit@m": [{ scope: "user", installPath: plugin }] } }),
          )
          await Bun.write(
            path.join(home, ".claude", "settings.json"),
            JSON.stringify({ enabledPlugins: { "kit@m": true } }),
          )
          await Bun.write(
            path.join(project, "supercode.json"),
            JSON.stringify({ compat: { claude: { skills: claude } } }),
          )
        })
        const described = yield* Effect.gen(function* () {
          const command = yield* Command.Service
          yield* ConfigCommandPlugin.Plugin.effect(
            host({
              command: {
                list: () => Effect.die("unused command.list"),
                transform: command.transform,
                reload: command.reload,
              },
            }),
          )
          return Object.fromEntries(
            yield* Effect.forEach(["og", "shared", "cc", "pc"], (name) =>
              command.get(name).pipe(Effect.map((item) => [name, item?.description] as const)),
            ),
          )
        }).pipe(
          Effect.provide(
            AppNodeBuilder.build(
              LayerNode.group([
                Command.node,
                Config.node,
                Bus.node,
                FSUtil.node,
                AppProcess.node,
                Global.node,
                Location.node,
                ShellSelect.node,
                Session.node,
                Job.node,
                Agent.node,
                TaskRunner.node,
                Watcher.node,
              ]),
              [
                Location.node.replace(
                  Layer.succeed(
                    Location.Service,
                    Location.Service.of(location({ directory: AbsolutePath.make(project) })),
                  ),
                ),
                Global.node.replace(Global.layerWith({ config: global, home })),
                Watcher.node.replace(Watcher.testLayer),
                ShellSelect.node.replace(shellLayer),
                Credential.node.replace(emptyCredentialNode),
                WellKnown.node.replace(emptyWellknownNode),
              ],
            ),
          ),
        )
        expect(described).toEqual({
          og: "opencode global",
          shared: "opencode project",
          cc: claude ? "claude" : undefined,
          pc: claude ? "plugin" : undefined,
        })
      }),
    )
})

function nextCommandUpdate(bus: Bus.Interface) {
  return bus
    .subscribe(Command.Event.Updated)
    .pipe(Stream.take(1), Stream.runDrain, Effect.forkScoped({ startImmediately: true }))
}

// Native directory watches start asynchronously; probe with unrelated files
// until the change feed delivers so command edits afterwards cannot be missed.
function watchReady(config: Config.Interface, directory: string) {
  return Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const seen = yield* Deferred.make<void>()
    const listener = yield* config.changes().pipe(
      Stream.runForEach(() => Deferred.succeed(seen, undefined).pipe(Effect.asVoid)),
      Effect.forkScoped({ startImmediately: true }),
    )
    yield* Effect.yieldNow
    const probe = path.join(directory, ".watch-probe")
    while (true) {
      yield* fs.writeFileString(probe, `ready-${Math.random()}`)
      const result = yield* Deferred.await(seen).pipe(Effect.timeoutOption("250 millis"))
      if (Option.isSome(result)) break
    }
    yield* Fiber.interrupt(listener)
    yield* fs.remove(probe, { force: true })
  }).pipe(
    Effect.timeoutOrElse({
      duration: "10 seconds",
      orElse: () => Effect.fail(new Error("timed out waiting for the config watch to become ready")),
    }),
  )
}

function directoryEntry(directory: string) {
  return new Directory({ type: "directory", path: AbsolutePath.make(directory) })
}

function markdown(description: string, template: string) {
  return `---\ndescription: ${description}\n---\n${template}`
}

function sourceCases() {
  return [
    {
      name: "created",
      prepare: () => Effect.void,
      mutate: (directory: string) =>
        Effect.promise(async () => {
          const file = path.join(directory, "review.md")
          await fs.writeFile(file, markdown("Review created", "Review created"))
          return [{ type: "create" as const, path: file }]
        }),
      verify: (command: Command.Interface) =>
        Effect.gen(function* () {
          expect((yield* command.get("review"))?.description).toBe("Review created")
        }),
    },
    {
      name: "updated",
      prepare: (directory: string) =>
        Effect.promise(() => fs.writeFile(path.join(directory, "review.md"), markdown("Review first", "Review first"))),
      mutate: (directory: string) =>
        Effect.promise(async () => {
          const file = path.join(directory, "review.md")
          await fs.writeFile(file, markdown("Review updated", "Review updated"))
          return [{ type: "update" as const, path: file }]
        }),
      verify: (command: Command.Interface) =>
        Effect.gen(function* () {
          expect((yield* command.get("review"))?.description).toBe("Review updated")
        }),
    },
    {
      name: "renamed",
      prepare: (directory: string) =>
        Effect.promise(() =>
          fs.writeFile(path.join(directory, "review.md"), markdown("Review renamed", "Review renamed")),
        ),
      mutate: (directory: string) =>
        Effect.promise(async () => {
          const previous = path.join(directory, "review.md")
          const next = path.join(directory, "release.md")
          await fs.rename(previous, next)
          return [
            { type: "delete" as const, path: previous },
            { type: "create" as const, path: next },
          ]
        }),
      verify: (command: Command.Interface) =>
        Effect.gen(function* () {
          expect(yield* command.get("review")).toBeUndefined()
          expect((yield* command.get("release"))?.description).toBe("Review renamed")
        }),
    },
    {
      name: "deleted",
      prepare: (directory: string) =>
        Effect.promise(() => fs.writeFile(path.join(directory, "review.md"), "Review deleted")),
      mutate: (directory: string) =>
        Effect.promise(async () => {
          const file = path.join(directory, "review.md")
          await fs.unlink(file)
          return [{ type: "delete" as const, path: file }]
        }),
      verify: (command: Command.Interface) =>
        Effect.gen(function* () {
          expect(yield* command.get("review")).toBeUndefined()
        }),
    },
  ] as const
}
