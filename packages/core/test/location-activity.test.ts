import { describe, expect } from "bun:test"
import { Context, Deferred, Duration, Effect, Layer, LayerMap, RcMap, Schema } from "effect"
import { TestClock } from "effect/testing"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { Form } from "@supercode/core/form"
import { Location } from "@supercode/core/location"
import { LocationActivity } from "@supercode/core/location-activity"
import { LocationServiceMap, type LocationServices } from "@supercode/core/location-services"
import { Project } from "@supercode/core/project"
import { ProjectTable } from "@supercode/core/project/sql"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { SessionEvent } from "@supercode/core/session/event"
import { SessionRunner } from "@supercode/core/session/runner/index"
import { SessionTable } from "@supercode/core/session/sql"
import { SessionStore } from "@supercode/core/session/store"
import { Workspace } from "@supercode/core/workspace"
import { testEffect } from "./lib/effect"

// Keep real execution ownership, location caching, forms, and eviction. The fixture
// runner waits on a form instead of making a model request before asking a question.
const locations = Layer.effect(
  LocationServiceMap.Service,
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const map = yield* LayerMap.make(
      (ref: Location.Ref) =>
        // The fixture only exercises these three Location services.
        // oxlint-disable-next-line typescript-eslint/no-unsafe-type-assertion
        Layer.merge(
          Layer.succeed(
            Location.Service,
            Location.Service.of({
              directory: ref.directory,
              workspaceID: ref.workspaceID,
              project: { id: Project.ID.global, directory: ref.directory, canonical: ref.directory },
            }),
          ),
          Layer.effect(
            SessionRunner.Service,
            Effect.gen(function* () {
              const forms = yield* Form.Service
              return SessionRunner.Service.of({
                drain: ({ sessionID }) =>
                  forms
                    .ask({
                      sessionID,
                      title: "Questions",
                      fields: [{ key: "runtime", type: "string" }],
                    })
                    .pipe(
                      Effect.orDie,
                      Effect.as(SessionRunner.DrainResult.Complete()),
                      Effect.onInterrupt(() => Effect.sleep("5 minutes")),
                    ),
              })
            }),
          ),
        ).pipe(
          Layer.provideMerge(Form.layer),
          Layer.provide(Layer.succeed(Bus.Service, bus)),
          Layer.fresh,
        ) as unknown as Layer.Layer<LocationServices>,
      { idleTimeToLive: Duration.infinity },
    )
    return {
      ...map,
      get: (ref: Location.Ref) => map.get(LocationServiceMap.canonical(ref)),
      contextEffect: (ref: Location.Ref) => map.contextEffect(LocationServiceMap.canonical(ref)),
      contextEffectOption: (ref: Location.Ref) => map.contextEffectOption(LocationServiceMap.canonical(ref)),
      invalidate: (ref: Location.Ref) => map.invalidate(LocationServiceMap.canonical(ref)),
    }
  }),
)

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      SessionStore.node,
      LocationServiceMap.node,
      SessionExecution.node,
      LocationActivity.node,
    ]),
    [
      LocationServiceMap.node.replace(
        makeGlobalNode({
          service: LocationServiceMap.Service,
          layer: locations,
          deps: [Bus.node],
        }),
      ),
    ],
  ),
)

describe("LocationActivity eviction", () => {
  for (const count of [1, 2]) {
    it.effect(`keeps ${count} executions waiting on human input and their location alive past the idle timeout`, () =>
      Effect.gen(function* () {
        const db = (yield* Database.Service).db
        const bus = yield* Bus.Service
        const map = yield* LocationServiceMap.Service
        const execution = yield* SessionExecution.Service
        const store = yield* SessionStore.Service
        const sessionIDs = Array.from({ length: count }, (_, index) => Session.ID.make(`ses_waiting_question_${index}`))
        const ref = LocationServiceMap.canonical({ directory: AbsolutePath.make("/project") })
        const idle = Location.Ref.make({ directory: ref.directory, workspaceID: Workspace.ID.make("wrk_idle") })
        yield* db
          .insert(ProjectTable)
          .values({ id: Project.ID.global, worktree: ref.directory, sandboxes: [] })
          .run()
          .pipe(Effect.orDie)
        yield* db
          .insert(SessionTable)
          .values(
            sessionIDs.map((sessionID) => ({
              id: sessionID,
              project_id: Project.ID.global,
              slug: "question",
              directory: ref.directory,
              title: "Waiting question",
              version: "test",
            })),
          )
          .run()
          .pipe(Effect.orDie)

        const created = yield* Deferred.make<void>()
        const pending: Form.Info[] = []
        const interrupted: SessionEvent.Execution.Interrupted["data"][] = []
        const unsubscribe = yield* bus.listen((event) =>
          Effect.gen(function* () {
            if (event.type === SessionEvent.Execution.Interrupted.type) {
              interrupted.push(Schema.decodeUnknownSync(SessionEvent.Execution.Interrupted.data)(event.data))
            }
            if (event.type !== Form.Event.Created.type) return
            pending.push(Schema.decodeUnknownSync(Form.Event.Created.data)(event.data).form)
            if (pending.length === count) yield* Deferred.succeed(created, undefined)
          }),
        )
        yield* Effect.addFinalizer(() => unsubscribe)
        yield* Effect.forEach(sessionIDs, (sessionID) =>
          execution.resume(sessionID).pipe(Effect.exit, Effect.forkScoped),
        )
        yield* Effect.addFinalizer(() =>
          Effect.forEach(sessionIDs, (sessionID) => execution.interrupt(sessionID)).pipe(
            Effect.andThen(TestClock.adjust("5 minutes")),
          ),
        )
        yield* Deferred.await(created)
        const context = yield* map.contextEffect(ref).pipe(Effect.scoped)
        const forms = Context.get(context, Form.Service)
        yield* Location.Service.pipe(Effect.provide(map.get(idle)), Effect.scoped)

        // Human input produces no durable activity while the question is pending.
        yield* TestClock.adjust("1 minute")
        yield* TestClock.adjust("62 minutes")
        yield* TestClock.adjust("1 minute")
        expect(Array.from(yield* execution.active).toSorted()).toEqual(sessionIDs.toSorted())
        expect((yield* store.listSuspended()).toSorted()).toEqual(sessionIDs.toSorted())
        expect(interrupted).toEqual([])
        for (const form of pending) expect((yield* forms.state(form.id)).status).toBe("pending")
        // The idle workspace graph is evicted; the one owned by running sessions is kept.
        expect(Array.from(yield* RcMap.keys(map.rcMap))).toEqual([ref])

        yield* Effect.forEach(sessionIDs, (sessionID) => execution.interrupt(sessionID))
        yield* TestClock.adjust("5 minutes")
        yield* Effect.forEach(sessionIDs, (sessionID) => execution.awaitIdle(sessionID))
        yield* TestClock.adjust("62 minutes")
        expect(yield* store.listSuspended()).toEqual([])
        expect(Array.from(yield* RcMap.keys(map.rcMap))).toEqual([])
      }),
    )
  }
})
