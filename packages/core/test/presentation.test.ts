import { describe, expect, setDefaultTimeout } from "bun:test"
import { Presentation as PresentationSchema } from "@supercode/schema/presentation"
import type { FileDiff } from "@supercode/schema/file-diff"
import { Effect, Layer } from "effect"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { KV } from "@supercode/core/kv"
import { Location } from "@supercode/core/location"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Presentation } from "@supercode/core/presentation"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

setDefaultTimeout(20_000)

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([Database.node, Bus.node, KV.node, Session.node, SessionExecution.node, LocationServiceMap.node]),
    [offlineModels],
  ),
)

const diffs: FileDiff.Info[] = []

const presentation = Presentation.layer.pipe(
  Layer.provide(
    Layer.effect(
      Session.Service,
      Effect.gen(function* () {
        const real = yield* Session.Service
        return Session.Service.of({ ...real, diff: () => Effect.succeed(diffs) })
      }),
    ),
  ),
)

const setup = Effect.gen(function* () {
  const tmp = yield* tmpdirScoped()
  const session = yield* Session.Service
  const created = yield* session.create({ location: Location.Ref.make({ directory: AbsolutePath.make(tmp.path) }) })
  return { session, created, service: yield* Presentation.Service }
})

const input = (desc: PresentationSchema.Descriptor, extra: Partial<PresentationSchema.ActInput> = {}) => ({
  descriptorID: desc.id,
  version: desc.version,
  revision: desc.revision,
  actionID: "open_diff",
  clientKey: crypto.randomUUID(),
  ...extra,
})

describe("Presentation", () => {
  it.live("derives a replayable descriptor with a bounded card and one named action", () =>
    Effect.gen(function* () {
      diffs.length = 0
      diffs.push(
        { file: "a.ts", patch: "", additions: 3, deletions: 1, status: "modified" },
        { file: "b.ts", patch: "", additions: 2, deletions: 0, status: "added" },
      )
      const { created, service } = yield* setup
      const first = yield* service.describe(created.id)
      expect(first).toMatchObject({
        id: `${created.id}:execution`,
        version: 1,
        sessionID: created.id,
        card: {
          kind: "execution",
          status: "completed",
          files: [
            { path: "a.ts", added: 3, removed: 1 },
            { path: "b.ts", added: 2, removed: 0 },
          ],
        },
        actions: [{ id: "open_diff" }],
      })
      expect(yield* service.describe(created.id)).toEqual(first)
    }).pipe(Effect.provide(presentation)),
  )

  it.live("caps files and offers no action for a Session without changes", () =>
    Effect.gen(function* () {
      diffs.length = 0
      const { created, service } = yield* setup
      expect((yield* service.describe(created.id)).actions).toEqual([])
      diffs.push(
        ...Array.from({ length: PresentationSchema.MAX_FILES + 10 }, (_, idx) => ({
          file: `f${idx}.ts`,
          patch: "",
          additions: 1,
          deletions: 0,
          status: "modified" as const,
        })),
      )
      expect((yield* service.describe(created.id)).card.files).toHaveLength(PresentationSchema.MAX_FILES)
    }).pipe(Effect.provide(presentation)),
  )

  it.live("completes open_diff once and replays the recorded outcome for a retried client key", () =>
    Effect.gen(function* () {
      diffs.length = 0
      diffs.push({ file: "a.ts", patch: "", additions: 1, deletions: 0, status: "modified" })
      const { created, service } = yield* setup
      const desc = yield* service.describe(created.id)
      const req = input(desc)
      const first = yield* service.act(created.id, req)
      expect(first).toEqual({
        status: "completed",
        revision: desc.revision,
        duplicate: false,
        navigation: { type: "diff", sessionID: created.id },
      })
      expect(yield* service.act(created.id, req)).toEqual({ ...first, duplicate: true })
    }).pipe(Effect.provide(presentation)),
  )

  it.live("rejects a stale revision and replays that rejection for the same key", () =>
    Effect.gen(function* () {
      diffs.length = 0
      diffs.push({ file: "a.ts", patch: "", additions: 1, deletions: 0, status: "modified" })
      const { session, created, service } = yield* setup
      const old = yield* service.describe(created.id)
      yield* Effect.sleep("5 millis")
      yield* session.rename({ sessionID: created.id, title: "renamed" })
      const current = yield* service.describe(created.id)
      expect(current.revision).toBeGreaterThan(old.revision)
      const req = input(old)
      const rejected = yield* service.act(created.id, req)
      expect(rejected).toEqual({ status: "rejected", reason: "stale", revision: current.revision, duplicate: false })
      expect(yield* service.act(created.id, req)).toEqual({ ...rejected, duplicate: true })
      expect(yield* service.act(created.id, input(current))).toMatchObject({ status: "completed", duplicate: false })
    }).pipe(Effect.provide(presentation)),
  )

  it.live("rejects unknown descriptors, versions and actions without a navigation", () =>
    Effect.gen(function* () {
      diffs.length = 0
      diffs.push({ file: "a.ts", patch: "", additions: 1, deletions: 0, status: "modified" })
      const { created, service } = yield* setup
      const desc = yield* service.describe(created.id)
      const reason = (extra: Partial<PresentationSchema.ActInput>) =>
        service
          .act(created.id, input(desc, extra))
          .pipe(Effect.map((out) => ({ status: out.status, reason: out.reason, navigation: out.navigation })))
      expect(yield* reason({ descriptorID: "other" })).toEqual({
        status: "rejected",
        reason: "unknown_descriptor",
        navigation: undefined,
      })
      expect(yield* reason({ version: 2 })).toEqual({
        status: "rejected",
        reason: "unsupported_version",
        navigation: undefined,
      })
      expect(yield* reason({ actionID: "run_shell" })).toEqual({
        status: "rejected",
        reason: "unknown_action",
        navigation: undefined,
      })
    }).pipe(Effect.provide(presentation)),
  )

  it.live("fails for an unknown Session", () =>
    Effect.gen(function* () {
      const service = yield* Presentation.Service
      const err = yield* service.describe(Session.ID.create()).pipe(Effect.flip)
      expect(err._tag).toBe("Session.NotFoundError")
    }).pipe(Effect.provide(presentation)),
  )
})
