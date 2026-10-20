import { describe, expect, test } from "bun:test"
import { DateTime, Effect, Layer } from "effect"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Instance } from "@supercode/core/instance/service"
import { Location } from "@supercode/core/location"
import { Project } from "@supercode/core/project"
import { Money } from "@supercode/schema/money"
import { ID, Info } from "@supercode/schema/session"
import { Session } from "@supercode/core/session"
import { Skill } from "@supercode/schema/skill"
import { AbsolutePath } from "@supercode/core/schema"
import { SessionExecutionKind } from "@supercode/core/session/execution-kind"
import { SessionExecution } from "@supercode/core/session/execution"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionMove } from "@supercode/core/session/move"
import { SessionPrompt } from "@supercode/core/session/prompt"
import { SessionProjector } from "@supercode/core/session/projector"
import { SessionRevert } from "@supercode/core/session/revert"
import { SessionSkill } from "@supercode/core/session/skill"
import { SessionStore } from "@supercode/core/session/store"
import { SessionTransfer } from "@supercode/core/session/transfer"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { FSUtil } from "@supercode/util/fs-util"
import { globalProjectNode } from "./lib/project"
import { promptLocationNode } from "./fixture/prompt-location"
import { testEffect } from "./lib/effect"

const harness = Info.make({
  id: ID.make("ses_harness_native_guard"),
  executionKind: "harness",
  harness: { provider: "codex" },
  projectID: Project.ID.global,
  cost: Money.USD.zero,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: DateTime.makeUnsafe(0), updated: DateTime.makeUnsafe(0) },
  location: Location.Ref.make({ directory: AbsolutePath.make("/harness") }),
})

const expectNativeGuard = (error: unknown, sessionID = harness.id) => {
  expect(error).toMatchObject({
    _tag: "Session.NativeExecutionRequiredError",
    sessionID,
  })
}

const guardIt = testEffect(AppNodeBuilder.build(LayerNode.group([FSUtil.node, Instance.node, Database.node, Bus.node])))

const moveIt = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([Database.node, Bus.node, SessionProjector.node, SessionStore.node, SessionMove.node]),
    [
      Project.node.replace(globalProjectNode),
      SessionStore.node.replace(Layer.mock(SessionStore.Service, { get: () => Effect.succeed(harness) })),
      SessionExecution.node.replace(SessionExecution.noopLayer),
    ],
  ),
)

const publicIt = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      SessionProjector.node,
      SessionStore.node,
      Session.node,
      SessionTransfer.node,
    ]),
    [
      Project.node.replace(globalProjectNode),
      LocationServiceMap.node.replace(promptLocationNode),
      SessionExecution.node.replace(SessionExecution.noopLayer),
    ],
  ),
)

describe("native Session compatibility guard", () => {
  test("leaves native and historical sessions available to native Core", async () => {
    await Effect.runPromise(
      SessionExecutionKind.requireNative({ ...harness, executionKind: "native", harness: undefined }),
    )
    await Effect.runPromise(
      SessionExecutionKind.requireNative({ ...harness, executionKind: undefined, harness: undefined }),
    )
  })

  test("treats a persisted harness binding as harness execution even when the kind is absent", async () => {
    expectNativeGuard(
      await Effect.runPromise(
        SessionExecutionKind.requireNative({ ...harness, executionKind: undefined }).pipe(Effect.flip),
      ),
    )
  })

  guardIt.effect("rejects a harness session before native prompt, skill, and revert work starts", () =>
    Effect.gen(function* () {
      const bus = yield* Bus.Service
      expectNativeGuard(
        yield* Effect.flip(
          SessionPrompt.prepare({
            session: harness,
            messageID: SessionMessage.ID.make("msg_harness_native_guard"),
            input: { text: "do not prepare this natively" },
          }),
        ),
      )
      expectNativeGuard(yield* Effect.flip(SessionSkill.get({ session: harness, skill: Skill.ID.make("guard") })))
      expectNativeGuard(
        yield* Effect.flip(
          SessionRevert.stage({
            session: harness,
            messageID: SessionMessage.ID.make("msg_harness_native_guard"),
          }),
        ),
      )
      expectNativeGuard(yield* Effect.flip(SessionRevert.clear(harness)))
      expectNativeGuard(yield* Effect.flip(SessionRevert.commit(bus, harness)))
    }),
  )

  moveIt.effect("rejects a harness session before probing or admitting a native move", () =>
    Effect.gen(function* () {
      const moves = yield* SessionMove.Service
      expect(
        yield* Effect.flip(moves.move({ sessionID: harness.id, directory: AbsolutePath.make("/destination") })),
      ).toMatchObject({
        _tag: "Session.NativeExecutionRequiredError",
        sessionID: harness.id,
      })
    }),
  )

  publicIt.effect("rejects harness sessions before native retry and transfer work", () =>
    Effect.gen(function* () {
      const session = yield* Session.Service
      const transfer = yield* SessionTransfer.Service
      const source = yield* session.create({
        id: ID.make("ses_harness_native_guard_public"),
        location: harness.location,
        executionKind: "harness",
        harness: { provider: "codex" },
      })
      const importedID = ID.make("ses_harness_native_guard_import")

      expectNativeGuard(yield* session.retry(source.id).pipe(Effect.flip), source.id)
      expectNativeGuard(yield* transfer.export({ sessionID: source.id }).pipe(Effect.flip), source.id)
      expectNativeGuard(
        yield* transfer
          .import({
            data: { info: { ...source, id: importedID, executionKind: undefined }, messages: [] },
            location: harness.location,
          })
          .pipe(Effect.flip),
        importedID,
      )
      expect((yield* session.get(importedID).pipe(Effect.flip))._tag).toBe("Session.NotFoundError")
    }),
  )
})
