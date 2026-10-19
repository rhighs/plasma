import { expect } from "bun:test"
import { AgentSettings } from "@supercode/core/agent-settings"
import { Bus } from "@supercode/core/bus"
import { Config } from "@supercode/core/config"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { AgentSettings as SettingsSchema } from "@supercode/schema/agent-settings"
import { Document, Info } from "@supercode/schema/config"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Effect, Fiber, Layer, Stream } from "effect"
import { testEffect } from "./lib/effect"

const user = new Document({ type: "document", info: new Info({ prompt_suggestion: true }) })
const project = new Document({
  type: "document",
  path: AbsolutePath.make("/project/supercode.json"),
  info: new Info({ prompt_suggestion: false }),
})

const fixture = (cfg: ReturnType<typeof Config.testLayer>) =>
  AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, AgentSettings.node, Config.node]), [
    Location.node.replace(Location.boundNode({ directory: AbsolutePath.make("/project") })),
    Config.node.replace(cfg),
  ])

const bare = Config.testLayer([])
const it = testEffect(fixture(Config.testLayer([user, project])))
const itBare = testEffect(Layer.merge(fixture(bare), bare))
const inline = new Document({ type: "document", info: new Info({ prompt_suggestion: false }) })
const projectOn = new Document({
  type: "document",
  path: AbsolutePath.make("/project/supercode.json"),
  info: new Info({ prompt_suggestion: true }),
})
const itLast = testEffect(fixture(Config.testLayer([projectOn, inline])))
const a = SessionID.make("ses_settings_a")
const b = SessionID.make("ses_settings_b")

const pref = (view: AgentSettings.View) => view.settings.find((item) => item.key === "prompt_suggestion")!

it.effect("reports effective value with the layer it came from", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const view = yield* settings.read(a)
    expect(pref(view)).toMatchObject({ value: false, scope: "project", layers: { user: true, project: false } })
    expect(view.settings.find((item) => item.key === "model")).toMatchObject({ writable: false, scope: "default" })
  }),
)

itLast.effect("last config entry wins regardless of path", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const view = yield* settings.read(a)
    expect(pref(view)).toMatchObject({ value: false, scope: "user", layers: { project: true, user: false } })
    expect(yield* settings.value(a, "prompt_suggestion")).toBe(false)
  }),
)

itBare.effect("session patch overrides this session only and reports before and after", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const first = yield* settings.read(a)
    const res = yield* settings.patch(a, { expected: first.revision, set: { prompt_suggestion: false } })
    expect(res).toMatchObject({
      type: "applied",
      changes: [{ key: "prompt_suggestion", after: false, apply: "next-turn" }],
    })
    expect(pref(yield* settings.read(a))).toMatchObject({ value: false, scope: "session" })
    expect(pref(yield* settings.read(b)).scope).toBe("default")
    expect(yield* settings.value(b, "prompt_suggestion")).toBeUndefined()
  }),
)

itBare.effect("a stale revision changes nothing", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const rev = (yield* settings.read(a)).revision
    yield* settings.patch(a, { expected: rev, set: { prompt_suggestion: false } })
    const stale = yield* settings.patch(a, { expected: rev, set: { prompt_suggestion: true } })
    expect(stale.type).toBe("stale")
    expect(yield* settings.value(a, "prompt_suggestion")).toBe(false)
    expect((yield* settings.rollback(a, rev)).type).toBe("stale")
  }),
)

itBare.effect("rejects unknown, forbidden, read-only and invalid keys atomically", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const rev = (yield* settings.read(a)).revision
    const res = yield* settings.patch(a, {
      expected: rev,
      set: { prompt_suggestion: false, permission: { bash: "allow" }, theme: "x", model: "a/b" },
    })
    expect(res).toEqual({
      type: "rejected",
      revision: rev,
      errors: [
        { key: "permission", reason: "forbidden" },
        { key: "theme", reason: "unknown" },
        { key: "model", reason: "read-only" },
      ],
    })
    const invalid = yield* settings.patch(a, { expected: rev, set: { prompt_suggestion: "yes" } })
    expect(invalid).toMatchObject({ type: "rejected", errors: [{ key: "prompt_suggestion", reason: "invalid" }] })
    expect(yield* settings.value(a, "prompt_suggestion")).toBeUndefined()
    expect((yield* settings.read(a)).revision).toBe(rev)
  }),
)

itBare.effect("rollback restores the previous value with a higher revision", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const r0 = (yield* settings.read(a)).revision
    const patched = yield* settings.patch(a, { expected: r0, set: { prompt_suggestion: false } })
    if (patched.type !== "applied") throw new Error("expected applied")
    const undone = yield* settings.rollback(a, patched.revision)
    expect(undone).toMatchObject({ type: "applied", changes: [{ key: "prompt_suggestion", before: false }] })
    if (undone.type !== "applied") throw new Error("expected applied")
    expect(undone.revision).toBeGreaterThan(patched.revision)
    expect(yield* settings.value(a, "prompt_suggestion")).toBeUndefined()
  }),
)

itBare.effect("a config change moves the revision so older expectations are stale", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const test = yield* Config.Test
    const rev = (yield* settings.read(a)).revision
    yield* test.setEntries([user])
    const view = yield* settings.read(a)
    expect(view.revision).toBeGreaterThan(rev)
    expect(pref(view)).toMatchObject({ value: true, scope: "user" })
    expect((yield* settings.patch(a, { expected: rev, set: { prompt_suggestion: false } })).type).toBe("stale")
  }),
)

itBare.effect("publishes a live update event for patch and rollback", () =>
  Effect.gen(function* () {
    const settings = yield* AgentSettings.Service
    const bus = yield* Bus.Service
    const fiber = yield* bus
      .subscribe([SettingsSchema.Event.Updated])
      .pipe(Stream.take(2), Stream.runCollect, Effect.forkScoped)
    yield* Effect.yieldNow
    const rev = (yield* settings.read(a)).revision
    const patched = yield* settings.patch(a, { expected: rev, set: { prompt_suggestion: false } })
    if (patched.type !== "applied") throw new Error("expected applied")
    yield* settings.rollback(a, patched.revision)
    const events = Array.from(yield* Fiber.join(fiber))
    expect(events.map((event) => event.data.cause)).toEqual(["patch", "rollback"])
    expect(events[0]?.data).toMatchObject({ sessionID: a, keys: ["prompt_suggestion"] })
  }),
)
