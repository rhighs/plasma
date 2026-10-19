import fs from "fs/promises"
import path from "path"
import { describe, expect, test } from "bun:test"
import { Deferred, Effect, Fiber, Layer, Schema, Stream } from "effect"
import { Config } from "@supercode/core/config"
import { Directory, Document, type Entry, Info } from "@supercode/schema/config"
import { ConfigSkillPlugin } from "@supercode/core/config/plugin/skill"
import { SkillFile } from "@supercode/core/config/plugin/skill-file"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Watcher } from "@supercode/core/filesystem/watcher"
import { Bus } from "@supercode/core/bus"
import { Credential } from "@supercode/core/credential"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Skill } from "@supercode/core/skill"
import { SkillDiscovery } from "@supercode/core/skill/discovery"
import { WellKnown } from "@supercode/core/wellknown"
import { emptyCredentialNode, emptyWellknownNode } from "../fixture/config-nodes"
import { tmpdir } from "../fixture/tmpdir"
import { location } from "../fixture/location"
import { testEffect } from "../lib/effect"
import { host } from "../plugin/host"

const emptyDiscovery = SkillDiscovery.Service.of({ pull: () => Effect.succeed([]) })
const watcherLayer = Watcher.testLayer
const it = testEffect(
  Layer.merge(AppNodeBuilder.build(LayerNode.group([Skill.node, Bus.node, FSUtil.node])), watcherLayer),
)
const decode = Schema.decodeUnknownSync(Info)

function write(directory: string, name: string, description: string) {
  return fs.writeFile(
    path.join(directory, name, "SKILL.md"),
    `---
name: ${name}
description: ${description}
---
# ${name}`,
  )
}

const startEntries = Effect.fnUntraced(function* (
  entries: Entry[],
  directory: string,
  home = directory,
  discovery = emptyDiscovery,
  compatibility: Config.CompatibilityRoots = { claude: [], agents: [], opencode: [] },
  config?: string,
) {
  const service = yield* Skill.Service
  const pluginHost = host({
    skill: {
      list: () => Effect.die("unused skill.list"),
      roots: () => Effect.die("unused skill.roots"),
      transform: service.transform,
      reload: service.reload,
    },
  })
  yield* ConfigSkillPlugin.Plugin.effect(pluginHost).pipe(
    Effect.provide(Config.testLayer(entries, compatibility)),
    Effect.provideService(SkillDiscovery.Service, discovery),
    Effect.provideService(Global.Service, Global.Service.of({ ...Global.make(config ? { config } : {}), home })),
    Effect.provideService(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(directory) }))),
  )
  return service
})

const start = (skills: string[], directory: string, discovery = emptyDiscovery) =>
  startEntries(
    [
      new Document({
        type: "document",
        info: decode({ skills }),
      }),
    ],
    directory,
    directory,
    discovery,
  )

const discover = (directory: string, global: string) =>
  Effect.gen(function* () {
    const config = yield* Config.Service
    return { entries: yield* config.entries(), compatibility: yield* config.compatibility!() }
  }).pipe(
    Effect.provide(
      AppNodeBuilder.build(LayerNode.group([Config.node, Bus.node]), [
        Location.node.replace(
          Layer.succeed(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(directory) }))),
        ),
        Global.node.replace(Global.layerWith({ config: global, home: path.join(global, "home") })),
        Credential.node.replace(emptyCredentialNode),
        WellKnown.node.replace(emptyWellknownNode),
        Watcher.node.replace(Watcher.testLayer),
      ]),
    ),
  )

function emitAndWait(update: Watcher.Update) {
  return Effect.gen(function* () {
    const watcher = yield* Watcher.Test
    const bus = yield* Bus.Service
    const deferred = yield* Deferred.make<void>()
    const fiber = yield* bus.subscribe(Skill.Event.Updated).pipe(
      Stream.runForEach(() => Deferred.succeed(deferred, undefined).pipe(Effect.asVoid)),
      Effect.forkScoped,
    )
    yield* Effect.yieldNow
    yield* watcher.emit(update)
    yield* Deferred.await(deferred).pipe(Effect.timeout("2 seconds"))
    yield* Fiber.interrupt(fiber)
  })
}

describe("SkillFile.parse", () => {
  test("parses root and nested skill ids and metadata flags", () => {
    const directory = "/repo/skills"
    expect(
      SkillFile.parse(
        directory,
        "/repo/skills/manual/SKILL.md",
        `---
name: Manual
description: Manual only
metadata:
  supercode/autoinvoke: false
---
# manual`,
      ),
    ).toEqual({
      _tag: "Parsed",
      skill: {
        id: Skill.ID.make("manual"),
        name: Skill.Name.make("Manual"),
        description: "Manual only",
        autoinvoke: false,
        path: AbsolutePath.make("/repo/skills/manual/SKILL.md"),
        content: "# manual",
      },
    })
    expect(SkillFile.parse(directory, "/repo/skills/foo.md", "# foo")).toMatchObject({
      _tag: "Parsed",
      skill: { id: Skill.ID.make("foo") },
    })
    expect(SkillFile.parse("/repo/skills/manual", "/repo/skills/manual/SKILL.md", "# manual")).toMatchObject({
      _tag: "Parsed",
      skill: { id: Skill.ID.make("manual"), name: Skill.Name.make("manual") },
    })
    expect(
      SkillFile.parse(directory, "/repo/skills/broken.md", "---\ndescription: foo: bar\nmetadata: [\n---\n# broken"),
    ).toEqual({ _tag: "Skipped", reason: "markdown" })
  })
})

describe("ConfigSkillPlugin.Plugin", () => {
  it.live("maps config entry types to skill directories", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const claude = path.join(tmp.path, "claude")
          const agents = path.join(tmp.path, "agents")
          const supercode = path.join(tmp.path, "supercode")
          const home = path.join(tmp.path, "home")
          const directory = path.join(tmp.path, "project")
          const expected = [
            path.join(claude, "skills"),
            path.join(agents, "skills"),
            path.join(supercode, "skill"),
            path.join(supercode, "skills"),
            path.join(home, "shared"),
            path.join(directory, "relative"),
          ]
          yield* Effect.promise(() => Promise.all(expected.map((item) => fs.mkdir(item, { recursive: true }))))

          yield* startEntries(
            [
              new Directory({ type: "directory", path: AbsolutePath.make(supercode) }),
              new Document({
                type: "document",
                info: decode({ skills: ["~/shared", "./relative"], compat: { claude: { skills: true } } }),
              }),
            ],
            directory,
            home,
            emptyDiscovery,
            { claude: [AbsolutePath.make(claude)], agents: [AbsolutePath.make(agents)], opencode: [] },
          )
          const watcher = yield* Watcher.Test
          expect(yield* watcher.subscriptions()).toEqual(expected.map((item) => ({ path: item, type: "directory" })))
        }),
      ),
    ),
  )

  it.live("loads directory and individual downloaded skill roots with later-source precedence", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const first = path.join(tmp.path, "first")
          const second = path.join(tmp.path, "second")
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(first, "review"), { recursive: true })
            await fs.mkdir(path.join(second, "deploy"), { recursive: true })
            await fs.mkdir(path.join(second, "review"), { recursive: true })
            await write(first, "review", "First")
            await write(second, "deploy", "Deploy")
            await write(second, "review", "Second")
          })
          const pulls: string[] = []
          const discovery = SkillDiscovery.Service.of({
            pull: (url) => {
              pulls.push(url)
              return Effect.succeed([
                AbsolutePath.make(path.join(second, "deploy")),
                AbsolutePath.make(path.join(second, "review")),
              ])
            },
          })

          const skill = yield* start([first, "https://example.test/skills/"], tmp.path, discovery)
          expect((yield* skill.list()).map((item) => item.id).toSorted()).toEqual([
            Skill.ID.make("deploy"),
            Skill.ID.make("review"),
          ])
          expect((yield* skill.list()).find((item) => item.id === "deploy")?.description).toBe("Deploy")
          expect((yield* skill.list()).find((item) => item.id === "review")?.description).toBe("Second")
          expect(pulls).toEqual(["https://example.test/skills/"])
        }),
      ),
    ),
  )

  it.live("prefers a worktree skill over the parent checkout copy", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const checkout = path.join(tmp.path, "repo")
          const worktree = path.join(checkout, ".worktrees", "feature")
          const parentSkills = path.join(checkout, ".agents", "skills")
          const worktreeSkills = path.join(worktree, ".agents", "skills")
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(checkout, ".git"), { recursive: true })
            await fs.mkdir(path.join(parentSkills, "review"), { recursive: true })
            await fs.mkdir(path.join(worktreeSkills, "review"), { recursive: true })
            await fs.writeFile(path.join(worktree, ".git"), "gitdir: ../../../.git/worktrees/feature\n")
            await write(parentSkills, "review", "Parent checkout")
            await write(worktreeSkills, "review", "Worktree")
          })

          const discovered = yield* discover(worktree, path.join(tmp.path, "global"))
          const skill = yield* startEntries(
            discovered.entries,
            worktree,
            path.join(tmp.path, "home"),
            emptyDiscovery,
            discovered.compatibility,
          )
          const review = (yield* skill.list()).find((item) => item.id === "review")

          expect(review?.description).toBe("Worktree")
          expect(review?.path).toBe(AbsolutePath.make(path.join(worktreeSkills, "review", "SKILL.md")))
        }),
      ),
    ),
  )

  it.live("keeps directory skills when a URL source fails", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(tmp.path, "review"), { recursive: true })
            await write(tmp.path, "review", "Available")
          })
          const url = "https://unreachable.example.test/skills/"
          const discovery = SkillDiscovery.Service.of({ pull: () => Effect.die(`failed to pull ${url}`) })

          const skill = yield* start([tmp.path, url], tmp.path, discovery)
          expect((yield* skill.list()).find((item) => item.id === "review")?.description).toBe("Available")
        }),
      ),
    ),
  )

  it.live("rescans directory sources when watched files change", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(tmp.path, "deploy"), { recursive: true })
            await write(tmp.path, "deploy", "Initial")
          })
          const skill = yield* start([tmp.path], tmp.path)
          expect((yield* skill.list()).find((item) => item.id === "deploy")?.description).toBe("Initial")

          const deploy = path.join(tmp.path, "deploy", "SKILL.md")
          yield* Effect.promise(() => write(tmp.path, "deploy", "Updated"))
          yield* emitAndWait({ type: "update", path: deploy })
          expect((yield* skill.list()).find((item) => item.id === "deploy")?.description).toBe("Updated")

          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(tmp.path, "review"), { recursive: true })
            await write(tmp.path, "review", "Review")
          })
          yield* emitAndWait({ type: "create", path: path.join(tmp.path, "review", "SKILL.md") })
          expect((yield* skill.list()).map((item) => item.id)).toEqual([
            Skill.ID.make("deploy"),
            Skill.ID.make("review"),
          ])

          yield* Effect.promise(() => fs.rm(path.join(tmp.path, "review"), { recursive: true }))
          yield* emitAndWait({ type: "delete", path: path.join(tmp.path, "review", "SKILL.md") })
          expect((yield* skill.list()).map((item) => item.id)).toEqual([Skill.ID.make("deploy")])
        }),
      ),
    ),
  )

  it.live("watches canonical directories behind symlinked skills", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const source = path.join(tmp.path, "source")
          const target = path.join(tmp.path, "target", "bro")
          const file = path.join(target, "SKILL.md")
          yield* Effect.promise(async () => {
            await fs.mkdir(source, { recursive: true })
            await fs.mkdir(target, { recursive: true })
            await fs.writeFile(file, "---\nname: bro\ndescription: Initial\n---\n# bro")
            await fs.symlink(target, path.join(source, "bro"), process.platform === "win32" ? "junction" : undefined)
          })

          const skill = yield* start([source], tmp.path)
          const watcher = yield* Watcher.Test
          expect((yield* skill.list()).find((item) => item.id === "bro")?.description).toBe("Initial")
          expect(yield* watcher.subscriptions()).toContainEqual({ path: target, type: "directory" })

          yield* Effect.promise(() => fs.writeFile(file, "---\nname: bro\ndescription: Updated\n---\n# bro"))
          yield* emitAndWait({ type: "update", path: file })
          expect((yield* skill.list()).find((item) => item.id === "bro")?.description).toBe("Updated")
        }),
      ),
    ),
  )

  it.live("reports every configured root, including Codex and profile roots, with its state", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const codex = path.join(tmp.path, ".codex", "skills")
          const profile = path.join(tmp.path, ".codex-work", "skills")
          const missing = path.join(tmp.path, "absent")
          const file = path.join(tmp.path, "not-a-dir")
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(codex, "plan"), { recursive: true })
            await fs.mkdir(path.join(profile, "ship"), { recursive: true })
            await write(codex, "plan", "Plan")
            await write(profile, "ship", "Ship")
            await fs.writeFile(file, "x")
          })

          const skill = yield* start(["~/.codex/skills", "~/.codex-work/skills", missing, file], tmp.path)

          expect((yield* skill.list()).map((item) => item.id).toSorted()).toEqual([
            Skill.ID.make("plan"),
            Skill.ID.make("ship"),
          ])
          expect(yield* skill.roots()).toEqual([
            { source: codex, type: "directory", status: "loaded", skills: 1 },
            { source: profile, type: "directory", status: "loaded", skills: 1 },
            { source: missing, type: "directory", status: "missing", skills: 0 },
            { source: file, type: "directory", status: "unreadable", skills: 0 },
          ])
        }),
      ),
    ),
  )

  it.live("terminates on a symlink loop and keeps the root loaded", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const source = path.join(tmp.path, "source")
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(source, "bro"), { recursive: true })
            await write(source, "bro", "Bro")
            await fs.symlink(
              source,
              path.join(source, "bro", "loop"),
              process.platform === "win32" ? "junction" : undefined,
            )
          })

          const skill = yield* start([source], tmp.path)

          expect((yield* skill.list()).map((item) => item.id)).toEqual([Skill.ID.make("bro")])
          expect(yield* skill.roots()).toEqual([{ source, type: "directory", status: "loaded", skills: 1 }])
        }),
      ),
    ),
  )

  it.live("reloads symlinked sources when their target changes", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const source = path.join(tmp.path, "source")
          const first = path.join(tmp.path, "first")
          const second = path.join(tmp.path, "second")
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(first, "bro"), { recursive: true })
            await fs.mkdir(path.join(second, "bro"), { recursive: true })
            await write(first, "bro", "First")
            await write(second, "bro", "Second")
            await fs.symlink(first, source, process.platform === "win32" ? "junction" : undefined)
          })

          const skill = yield* start([source], tmp.path)
          const watcher = yield* Watcher.Test
          expect((yield* skill.list()).find((item) => item.id === "bro")?.description).toBe("First")
          expect(yield* watcher.subscriptions()).toEqual([
            { path: first, type: "directory" },
            { path: source, type: "file" },
          ])

          yield* Effect.promise(async () => {
            await fs.unlink(source)
            await fs.symlink(second, source, process.platform === "win32" ? "junction" : undefined)
          })
          yield* emitAndWait({ type: "update", path: source })

          expect((yield* skill.list()).find((item) => item.id === "bro")?.description).toBe("Second")
          expect(yield* watcher.subscriptions()).toEqual([
            { path: first, type: "directory" },
            { path: source, type: "file" },
            { path: second, type: "directory" },
            { path: source, type: "file" },
          ])
        }),
      ),
    ),
  )

  it.live("follows missing source directories as their parents appear", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const source = path.join(tmp.path, "generated", "skills")
          const skill = yield* start([source], tmp.path)
          const watcher = yield* Watcher.Test
          expect(yield* skill.list()).toEqual([])
          expect(yield* watcher.subscriptions()).toEqual([{ path: path.join(tmp.path, "generated"), type: "file" }])

          yield* Effect.promise(() => fs.mkdir(path.join(tmp.path, "generated")))
          yield* emitAndWait({ type: "create", path: path.join(tmp.path, "generated") })
          yield* Effect.promise(async () => {
            await fs.mkdir(path.join(source, "deploy"), { recursive: true })
            await write(source, "deploy", "Deploy")
          })
          yield* emitAndWait({ type: "create", path: source })
          expect((yield* skill.list()).map((item) => item.id)).toEqual([Skill.ID.make("deploy")])
        }),
      ),
    ),
  )

  for (const claude of [false, true])
    it.live(`orders global and project roots with claude ${claude ? "on" : "off"}`, () =>
      Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
        Effect.flatMap((tmp) =>
          Effect.gen(function* () {
            const global = path.join(tmp.path, "global")
            const home = path.join(global, "home")
            const project = path.join(tmp.path, "project")
            const plugin = path.join(tmp.path, "plugins", "kit")
            const put = async (root: string, name: string) => {
              await fs.mkdir(path.join(root, name), { recursive: true })
              await write(root, name, root)
            }
            yield* Effect.promise(async () => {
              await fs.mkdir(project, { recursive: true })
              await put(path.join(home, ".agents", "skills"), "a")
              await put(path.join(global, "skills"), "a")
              await put(path.join(global, "skills"), "b")
              await put(path.join(project, ".agents", "skills"), "b")
              await put(path.join(project, ".agents", "skills"), "c")
              await put(path.join(project, ".supercode", "skills"), "c")
              await put(path.join(project, ".opencode", "skills"), "d")
              await put(path.join(project, ".agents", "skills"), "d")
              await put(path.join(home, ".claude", "skills"), "e")
              await put(path.join(tmp.path, "opencode", "skill"), "f")
              await put(path.join(home, ".claude", "skills"), "g")
              await put(path.join(home, ".agents", "skills"), "g")
              await put(path.join(plugin, "skills"), "h")
              await put(path.join(tmp.path, "plugins", "off", "skills"), "i")
              await put(path.join(project, ".claude", "skills"), "j")
              await fs.mkdir(path.join(project, ".agents", "skills", "k"), { recursive: true })
              await fs.writeFile(
                path.join(project, ".agents", "skills", "k", "SKILL.md"),
                "---\nname: k\ndescription: spec fields\nlicense: MIT\nallowed-tools: Bash(git:*) Read\ncompatibility: any\nmetadata:\n  author: me\n---\n# k",
              )
              await Bun.write(
                path.join(home, ".claude", "plugins", "installed_plugins.json"),
                JSON.stringify({
                  version: 2,
                  plugins: {
                    "kit@market": [{ scope: "user", installPath: plugin }],
                    "off@market": [{ scope: "user", installPath: path.join(tmp.path, "plugins", "off") }],
                  },
                }),
              )
              await Bun.write(
                path.join(home, ".claude", "settings.json"),
                JSON.stringify({ enabledPlugins: { "kit@market": true, "off@market": false } }),
              )
              if (claude)
                await Bun.write(
                  path.join(project, "supercode.json"),
                  JSON.stringify({ compat: { claude: { skills: true } } }),
                )
            })

            const discovered = yield* discover(project, global)
            const skill = yield* startEntries(
              discovered.entries,
              project,
              home,
              emptyDiscovery,
              discovered.compatibility,
              global,
            )
            const scopes = Object.fromEntries((yield* skill.list()).map((item) => [item.id, item.scope]))
            expect(scopes).toMatchObject({ a: "user", g: "user", b: "project", c: "project", d: "project" })
            const origin = Object.fromEntries((yield* skill.list()).map((item) => [item.id, item.description]))
            expect(origin).toEqual({
              a: path.join(global, "skills"),
              b: path.join(project, ".agents", "skills"),
              c: path.join(project, ".supercode", "skills"),
              d: path.join(project, ".agents", "skills"),
              f: path.join(tmp.path, "opencode", "skill"),
              g: path.join(home, ".agents", "skills"),
              k: "spec fields",
              ...(claude
                ? {
                    e: path.join(home, ".claude", "skills"),
                    h: path.join(plugin, "skills"),
                    j: path.join(project, ".claude", "skills"),
                  }
                : {}),
            })
          }),
        ),
      ),
    )
})
