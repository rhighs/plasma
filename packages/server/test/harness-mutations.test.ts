import { expect } from "bun:test"
import { HarnessController } from "@supercode/core/harness/controller"
import { HarnessReadiness } from "@supercode/core/harness/readiness"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { Context, Effect, Layer } from "effect"
import { HttpEffect, HttpRouter, HttpServer } from "effect/unstable/http"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { createEmbeddedRoutes } from "../src/routes"

const runID = Harness.RunID.make("hrun_http_mutation")
const launchID = Harness.LaunchID.make("hlaunch_http_mutation")
const interactionID = Harness.InteractionID.make("hint_http_mutation")

const readiness = HarnessReadiness.node.replace(
  Layer.succeed(HarnessReadiness.Service, {
    probe: ({ provider }) =>
      Effect.succeed({
        state: "ready",
        protocol: provider === "codex" ? "codex-app-server" : "claude-stream-json",
      } as const),
  } satisfies HarnessReadiness.Interface),
)

const setup = () =>
  Effect.gen(function* () {
    const directory = yield* tmpdirScoped()
    const calls: Array<{ readonly operation: string; readonly input: unknown }> = []
    const controller: HarnessController.Interface = {
      run: (input) =>
        Effect.sync(() => {
          calls.push({ operation: "run", input })
          return { id: input.id ?? runID, launchID, text: input.text, dispatch: "acknowledged" }
        }),
      steer: (input) =>
        Effect.sync(() => {
          calls.push({ operation: "steer", input })
          return true
        }),
      interrupt: (sessionID) =>
        Effect.sync(() => {
          calls.push({ operation: "interrupt", input: sessionID })
          return true
        }),
      respond: (input) =>
        Effect.sync(() => {
          calls.push({ operation: "respond", input })
          return {
            id: input.interactionID,
            runID,
            kind: "approval",
            prompt: "Allow the server-owned provider to continue?",
            status: "settled",
            outcome: input.outcome,
          }
        }),
      recover: (sessionID) =>
        Effect.sync(() => {
          calls.push({ operation: "recover", input: sessionID })
        }),
      remove: (input) =>
        input.finalize().pipe(
          Effect.andThen(
            Effect.sync(() => {
              calls.push({ operation: "remove", input: input.sessionID })
            }),
          ),
        ),
    }
    const context = yield* Layer.build(
      createEmbeddedRoutes(
        {
          database: { path: ":memory:" },
          models: { fetch: false },
          config: {
            directory: directory.path,
            project: false,
            content: JSON.stringify({
              harness: { enabled: true, providers: { codex: { executable: process.execPath } } },
            }),
          },
          fs: { filewatcher: false },
        },
        [HarnessController.node.replace(Layer.succeed(HarnessController.Service, controller)), readiness],
      ).pipe(Layer.provide(HttpServer.layerServices)),
    )
    const handler = Context.get(context, HttpRouter.HttpRouter)
      .asHttpEffect()
      .pipe(HttpEffect.toWebHandlerWith(context))
    const headers = { "x-supercode-directory": encodeURIComponent(directory.path) }
    const request = (path: string, body?: unknown, method = "POST") =>
      Effect.promise(() =>
        handler(
          new Request(`http://supercode.local${path}`, {
            method,
            headers: body === undefined ? headers : { ...headers, "content-type": "application/json" },
            ...(body === undefined ? {} : { body: JSON.stringify(body) }),
          }),
        ),
      )
    const json = (response: Response) => Effect.promise<unknown>(() => response.json())

    return {
      calls,
      create: () => request("/api/harness", { provider: "codex", location: { directory: directory.path } }),
      json,
      request,
      sessions: Context.get(context, Session.Service),
    }
  })

it.live("routes every harness mutation through the server-owned controller", () =>
  Effect.gen(function* () {
    const harness = yield* setup()
    const createdResponse = yield* harness.create()
    expect(createdResponse.status).toBe(200)
    const created = (yield* harness.json(createdResponse)) as { data: { snapshot: { sessionID: SessionID } } }
    const sessionID = created.data.snapshot.sessionID

    const runResponse = yield* harness.request(`/api/harness/${sessionID}/run`, {
      id: runID,
      text: "Run through the server-owned controller",
    })
    expect(runResponse.status).toBe(200)
    expect(yield* harness.json(runResponse)).toEqual({
      data: { id: runID, launchID, text: "Run through the server-owned controller", dispatch: "acknowledged" },
    })

    const steerResponse = yield* harness.request(`/api/harness/${sessionID}/steer`, {
      id: runID,
      text: "Use the focused path",
    })
    expect(steerResponse.status).toBe(200)
    expect(yield* harness.json(steerResponse)).toEqual({ accepted: true })

    const interruptResponse = yield* harness.request(`/api/harness/${sessionID}/interrupt`)
    expect(interruptResponse.status).toBe(200)
    expect(yield* harness.json(interruptResponse)).toEqual({ interrupted: true })

    const response = yield* harness.request(`/api/harness/${sessionID}/interaction/${interactionID}/respond`, {
      outcome: "accepted",
      answer: "The private answer stays with the controller",
    })
    expect(response.status).toBe(200)
    expect(yield* harness.json(response)).toEqual({
      data: {
        id: interactionID,
        runID,
        kind: "approval",
        prompt: "Allow the server-owned provider to continue?",
        status: "settled",
        outcome: "accepted",
      },
    })

    const recoverResponse = yield* harness.request(`/api/harness/${sessionID}/recover`)
    expect(recoverResponse.status).toBe(200)
    expect(yield* harness.json(recoverResponse)).toMatchObject({ data: { snapshot: { sessionID } } })

    expect(harness.calls).toEqual([
      {
        operation: "run",
        input: { sessionID, id: runID, text: "Run through the server-owned controller" },
      },
      { operation: "steer", input: { sessionID, id: runID, text: "Use the focused path" } },
      { operation: "interrupt", input: sessionID },
      {
        operation: "respond",
        input: {
          sessionID,
          interactionID,
          outcome: "accepted",
          answer: "The private answer stays with the controller",
        },
      },
      { operation: "recover", input: sessionID },
    ])
  }),
)

it.live("rejects native and unknown sessions before harness mutation dispatch", () =>
  Effect.gen(function* () {
    const harness = yield* setup()
    const native = yield* harness.sessions.create({
      id: SessionID.make("ses_harness_http_native"),
      title: "Native session",
      location: { directory: AbsolutePath.make((yield* tmpdirScoped()).path) },
    })
    const nativeMutations = [
      { path: `/api/harness/${native.id}/run`, body: { id: runID, text: "Wrong kind" } },
      { path: `/api/harness/${native.id}/steer`, body: { id: runID, text: "Wrong kind" } },
      { path: `/api/harness/${native.id}/interrupt` },
      {
        path: `/api/harness/${native.id}/interaction/${interactionID}/respond`,
        body: { outcome: "declined" },
      },
      { path: `/api/harness/${native.id}/recover` },
    ]

    for (const mutation of nativeMutations) {
      const response = yield* harness.request(mutation.path, mutation.body)
      expect(response.status).toBe(400)
      expect(yield* harness.json(response)).toMatchObject({ _tag: "InvalidRequestError" })
    }

    const unknown = SessionID.make("ses_harness_http_unknown")
    const unknownResponse = yield* harness.request(`/api/harness/${unknown}/run`, {
      id: runID,
      text: "Unknown session",
    })
    expect(unknownResponse.status).toBe(404)
    expect(yield* harness.json(unknownResponse)).toMatchObject({ _tag: "SessionNotFoundError", sessionID: unknown })
    expect(harness.calls).toEqual([])
  }),
)

it.live("deletes harness sessions through the server-owned controller", () =>
  Effect.gen(function* () {
    const harness = yield* setup()
    const createdResponse = yield* harness.create()
    const created = (yield* harness.json(createdResponse)) as { data: { snapshot: { sessionID: SessionID } } }
    const sessionID = created.data.snapshot.sessionID

    const removed = yield* harness.request(`/api/session/${sessionID}`, undefined, "DELETE")

    expect(removed.status).toBe(204)
    expect(yield* Effect.result(harness.sessions.get(sessionID))).toMatchObject({
      _tag: "Failure",
      failure: { _tag: "Session.NotFoundError", sessionID },
    })
    expect(harness.calls).toEqual([{ operation: "remove", input: sessionID }])
  }),
)
