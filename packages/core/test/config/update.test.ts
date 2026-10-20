import path from "path"
import fs from "fs/promises"
import { describe, expect } from "bun:test"
import { Event, type Patch } from "@supercode/schema/config"
import { Bus } from "@supercode/core/bus"
import { Config } from "@supercode/core/config"
import { ConfigProviderPlugin } from "@supercode/core/config/plugin/provider"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Integration } from "@supercode/core/integration"
import { Plugin } from "@supercode/core/plugin"
import { PluginHost } from "@supercode/core/plugin/host"
import { Provider } from "@supercode/core/provider"
import { Reference } from "@supercode/core/reference"
import { Location } from "@supercode/core/location"
import { Credential } from "@supercode/core/credential"
import { WellKnown } from "@supercode/core/wellknown"
import { AbsolutePath } from "@supercode/core/schema"
import { Global } from "@supercode/util/global"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Effect, Exit, Fiber, Layer, Stream } from "effect"
import { testEffect } from "../lib/effect"
import { PluginTestLayer } from "../plugin/fixture"
import { emptyCredentialNode, emptyWellknownNode } from "../fixture/config-nodes"
import { location } from "../fixture/location"
import { tmpdir } from "../fixture/tmpdir"

const it = testEffect(PluginTestLayer)

describe("Config.update", () => {
  it.live("writes several keys and keeps jsonc comments", () =>
    withGlobal(
      '{\n  // keep me\n  "shell": "bash",\n}\n',
      Effect.fnUntraced(function* (file) {
        const config = yield* Config.Service
        yield* update({ model: "anthropic/claude", goal: { auto_continue: true } })
        const text = yield* read(file)
        expect(text).toContain("// keep me")
        const entries = yield* config.entries()
        expect(Config.latest(entries, "model")).toEqual({ providerID: "anthropic", model: "claude" } as never)
        expect(Config.latest(entries, "goal")).toEqual({ auto_continue: true })
        expect(Config.latest(entries, "shell")).toBe("bash")
        expect(text).toContain('"model": "anthropic/claude"')
      }),
    ),
  )

  it.live("adds and removes one provider entry without touching others", () =>
    withGlobal(
      JSON.stringify({ providers: { other: { name: "Other" } } }),
      Effect.fnUntraced(function* (file) {
        yield* update({ providers: { localai: { name: "Local", models: { chat: { name: "Chat" } } } } })
        expect(JSON.parse(yield* read(file)).providers).toEqual({
          other: { name: "Other" },
          localai: { name: "Local", models: { chat: { name: "Chat" } } },
        })
        yield* update({ providers: { localai: null } })
        expect(JSON.parse(yield* read(file)).providers).toEqual({ other: { name: "Other" } })
      }),
    ),
  )

  it.live("patches one agent's model and leaves its other fields", () =>
    withGlobal(
      JSON.stringify({
        agents: { build: { system: "keep build" }, title: { system: "keep title" } },
      }),
      Effect.fnUntraced(function* (file) {
        yield* update({ agents: { title: { model: "acme/small" } } })
        expect(JSON.parse(yield* read(file)).agents).toEqual({
          build: { system: "keep build" },
          title: { system: "keep title", model: "acme/small" },
        })
        yield* update({ agents: { title: { model: null } } })
        expect(JSON.parse(yield* read(file)).agents).toEqual({
          build: { system: "keep build" },
          title: { system: "keep title" },
        })
      }),
    ),
  )

  it.live("replaces one hook event and leaves others", () =>
    withGlobal(
      JSON.stringify({
        hooks: { BeforeTool: [{ command: "old" }], AfterTool: [{ command: "keep" }] },
      }),
      Effect.fnUntraced(function* (file) {
        yield* update({ hooks: { BeforeTool: [{ command: "a" }, { command: "b", matcher: "bash" }] } })
        expect(JSON.parse(yield* read(file)).hooks).toEqual({
          BeforeTool: [{ command: "a" }, { command: "b", matcher: "bash" }],
          AfterTool: [{ command: "keep" }],
        })
      }),
    ),
  )

  it.live("rejects an invalid value and leaves the file unchanged", () =>
    withGlobal(
      '{ "workflow": { "max_tasks": 5 } }\n',
      Effect.fnUntraced(function* (file) {
        const before = yield* read(file)
        const exit = yield* update({ workflow: { max_parallel: 0 } }).pipe(Effect.exit)
        expect(Exit.isFailure(exit)).toBe(true)
        expect(failure(exit)).toMatchObject({ _tag: "Config.PatchInvalid", path: ["workflow"] })
        expect(yield* read(file)).toBe(before)
      }),
    ),
  )

  it.live("refuses harness updates because launch settings are file-only", () =>
    withGlobal(
      "{}\n",
      Effect.fnUntraced(function* (file) {
        const before = yield* read(file)
        const exit = yield* update({ harness: { enabled: true } } as never).pipe(Effect.exit)
        expect(Exit.isFailure(exit)).toBe(true)
        expect(failure(exit)).toMatchObject({ _tag: "Config.PatchInvalid", path: ["harness"] })
        expect(yield* read(file)).toBe(before)
      }),
    ),
  )

  it.live("creates supercode.jsonc when no global file exists", () =>
    withGlobal(
      undefined,
      Effect.fnUntraced(function* (file) {
        const config = yield* Config.Service
        yield* update({ shell: "bash" })
        expect(path.basename(file)).toBe("supercode.jsonc")
        expect(JSON.parse(yield* read(file))).toEqual({ shell: "bash" })
        expect(Config.latest(yield* config.entries(), "shell")).toBe("bash")
      }),
    ),
  )

  it.live("patches a legacy-shaped global file that reload accepts", () =>
    withGlobal(
      JSON.stringify({ autoshare: true, snapshot: false }),
      Effect.fnUntraced(function* (file) {
        const config = yield* Config.Service
        yield* update({ experimental: { subagent_depth: 2 } })
        const entries = yield* config.entries()
        expect(Config.latest(entries, "share")).toBe("auto")
        expect(Config.latest(entries, "experimental")?.subagent_depth).toBe(2)
        expect(JSON.parse(yield* read(file))).toMatchObject({ autoshare: true, experimental: { subagent_depth: 2 } })
      }),
    ),
  )

  it.live("refuses every patch when the global file is already invalid", () =>
    withGlobal(
      '{ "shell": \n',
      Effect.fnUntraced(function* (file) {
        const exit = yield* update({ shell: "zsh" }).pipe(Effect.exit)
        expect(failure(exit)).toMatchObject({ _tag: "Config.GlobalInvalid" })
        expect(yield* read(file)).toBe('{ "shell": \n')
      }),
    ),
  )

  it.live("returns the raw global document without substitution", () =>
    withGlobal(
      '{\n  // raw\n  "providers": { "x": { "headers": { "Authorization": "{env:SUPERCODE_UPDATE_TOKEN}" } } }\n}\n',
      Effect.fnUntraced(function* () {
        const config = yield* Config.Service
        expect(yield* config.global!()).toEqual({
          providers: { x: { headers: { Authorization: "{env:SUPERCODE_UPDATE_TOKEN}" } } },
        })
      }),
    ),
  )

  it.live("resolves after the new value is visible", () =>
    withGlobal(
      "{}",
      Effect.fnUntraced(function* () {
        const config = yield* Config.Service
        yield* update({ compaction: { keep: { tokens: 100 } }, model_tiers: { fast: "a/b" } })
        const entries = yield* config.entries()
        expect(Config.latest(entries, "compaction")?.keep?.tokens).toBe(100)
        expect(Config.latest(entries, "model_tiers")?.fast).toEqual({ providerID: "a", model: "b" } as never)
      }),
    ),
  )

  it.live("publishes config.updated and makes a configured provider available", () =>
    withGlobal(
      "{}",
      Effect.fnUntraced(function* () {
        const bus = yield* Bus.Service
        const plugins = yield* Plugin.Service
        const providers = yield* Provider.Service
        const integrations = yield* Integration.Service
        yield* ConfigProviderPlugin.Plugin.effect(yield* PluginHost.make(plugins))
        const updated = yield* bus.subscribe(Event.Updated).pipe(Stream.runHead, Effect.forkScoped)
        yield* Effect.yieldNow
        yield* update({ providers: { localai: { name: "Local", models: { chat: { name: "Chat" } } } } })
        yield* Fiber.join(updated)
        yield* waitUntil(
          Effect.gen(function* () {
            return (
              (yield* providers.get(Provider.ID.make("localai"))) !== undefined &&
              (yield* integrations.get(Integration.ID.make("localai"))) !== undefined
            )
          }),
        )
      }),
    ),
  )
})

const update = Effect.fnUntraced(function* (patch: Patch) {
  const config = yield* Config.Service
  return yield* config.update!(patch)
})

const read = (file: string) => Effect.promise(() => fs.readFile(file, "utf8"))

function failure<E>(exit: Exit.Exit<unknown, E>) {
  if (Exit.isSuccess(exit)) return undefined
  return exit.cause.reasons.find((reason) => reason._tag === "Fail")?.error
}

function withGlobal<A, E, R>(text: string | undefined, body: (file: string) => Effect.Effect<A, E, R>) {
  return Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
    Effect.flatMap((tmp) => {
      const dir = path.join(tmp.path, "global")
      const file = path.join(dir, text === undefined ? "supercode.jsonc" : "supercode.json")
      return Effect.promise(async () => {
        await fs.mkdir(path.join(tmp.path, "project"), { recursive: true })
        await fs.mkdir(path.join(tmp.path, "home"), { recursive: true })
        await fs.mkdir(dir, { recursive: true })
        if (text !== undefined) await Bun.write(file, text)
      }).pipe(Effect.andThen(body(file).pipe(Effect.provide(liveConfig(tmp.path)))))
    }),
  )
}

function liveConfig(root: string) {
  return AppNodeBuilder.build(LayerNode.group([Config.node, Bus.node, Reference.node, Global.node, Location.node]), [
    Config.node.replace(Config.configured({ global: true, project: false })),
    Location.node.replace(
      Layer.succeed(
        Location.Service,
        Location.Service.of(location({ directory: AbsolutePath.make(path.join(root, "project")) })),
      ),
    ),
    Global.node.replace(Global.layerWith({ config: path.join(root, "global"), home: path.join(root, "home") })),
    Credential.node.replace(emptyCredentialNode),
    WellKnown.node.replace(emptyWellknownNode),
  ])
}

const waitUntil = Effect.fnUntraced(function* (condition: Effect.Effect<boolean>) {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (yield* condition) return
    yield* Effect.sleep("10 millis")
  }
  return yield* Effect.die("Timed out waiting for config reload")
})
