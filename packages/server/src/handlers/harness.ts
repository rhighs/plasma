import { Config } from "@supercode/core/config"
import { HarnessConfig } from "@supercode/core/harness/config"
import { HarnessController } from "@supercode/core/harness/controller"
import { HarnessProcess } from "@supercode/core/harness/process"
import { HarnessRuntime } from "@supercode/core/harness/runtime"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Harness } from "@supercode/schema/harness"
import {
  ConflictError,
  InvalidCursorError,
  InvalidRequestError,
  ServiceUnavailableError,
  SessionNotFoundError,
} from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"

export const HarnessHandler = HttpApiBuilder.group(Api, "server.harness", (handlers) =>
  Effect.succeed(
    handlers
      .handle(
        "harness.capability",
        Effect.fn(function* () {
          const runtime = yield* HarnessRuntime.Service
          return { data: yield* runtime.capabilities() }
        }),
      )
      .handle(
        "harness.config",
        Effect.fn(function* () {
          const config = yield* Config.Service
          const settings = HarnessConfig.resolve(yield* config.entries())
          return {
            data: {
              enabled: settings.enabled,
              ...(settings.default === undefined ? {} : { default: settings.default }),
              providers: {
                codex: { enabled: settings.providers.codex.enabled },
                claude: { enabled: settings.providers.claude.enabled },
              },
            },
          }
        }),
      )
      .handle(
        "harness.create",
        Effect.fn(function* (ctx) {
          const location = ctx.payload.location ?? { directory: AbsolutePath.make(process.cwd()) }
          const locations = yield* LocationServiceMap.Service
          const session = yield* Effect.gen(function* () {
            const runtime = yield* HarnessRuntime.Service
            return yield* runtime.create({
              provider: ctx.payload.provider,
              ...(ctx.payload.title === undefined ? {} : { title: ctx.payload.title }),
              location,
            })
          }).pipe(Effect.provide(locations.get(location)), mapCreateError)
          return {
            data: yield* detail(session.id).pipe(
              Effect.provide(locations.get(location)),
              Effect.catchTag(
                "SessionNotFoundError",
                (error) =>
                  new ConflictError({
                    resource: error.sessionID,
                    message: `Harness session disappeared during creation: ${error.sessionID}`,
                  }),
              ),
            ),
          }
        }),
      )
      .handle(
        "harness.detail",
        Effect.fn(function* (ctx) {
          return { data: yield* detail(ctx.params.sessionID) }
        }),
      )
      .handle(
        "harness.snapshot",
        Effect.fn(function* (ctx) {
          return { data: yield* snapshot(ctx.params.sessionID) }
        }),
      )
      .handle(
        "harness.log",
        Effect.fn(function* (ctx) {
          const value = yield* replay(
            ctx.params.sessionID,
            ctx.query.after === undefined
              ? undefined
              : Harness.ReplayCursor.make({ sessionID: ctx.params.sessionID, watermark: ctx.query.after }),
            ctx.query.limit,
          )
          if (value.expired)
            return yield* new InvalidCursorError({
              message: "Harness replay cursor expired; request a fresh snapshot.",
            })
          return { data: value.log }
        }),
      )
      .handle(
        "harness.run",
        Effect.fn(function* (ctx) {
          yield* requireHarness(ctx.params.sessionID)
          const controller = yield* HarnessController.Service
          return {
            data: yield* controller.run({ sessionID: ctx.params.sessionID, ...ctx.payload }).pipe(mapRunError),
          }
        }),
      )
      .handle(
        "harness.steer",
        Effect.fn(function* (ctx) {
          yield* requireHarness(ctx.params.sessionID)
          const controller = yield* HarnessController.Service
          return {
            accepted: yield* controller.steer({ sessionID: ctx.params.sessionID, ...ctx.payload }).pipe(mapSteerError),
          }
        }),
      )
      .handle(
        "harness.interrupt",
        Effect.fn(function* (ctx) {
          yield* requireHarness(ctx.params.sessionID)
          const controller = yield* HarnessController.Service
          return { interrupted: yield* controller.interrupt(ctx.params.sessionID).pipe(mapInterruptError) }
        }),
      )
      .handle(
        "harness.interaction.respond",
        Effect.fn(function* (ctx) {
          yield* requireHarness(ctx.params.sessionID)
          const controller = yield* HarnessController.Service
          return {
            data: yield* controller
              .respond({ sessionID: ctx.params.sessionID, interactionID: ctx.params.interactionID, ...ctx.payload })
              .pipe(mapRespondError),
          }
        }),
      )
      .handle(
        "harness.recover",
        Effect.fn(function* (ctx) {
          yield* requireHarness(ctx.params.sessionID)
          const controller = yield* HarnessController.Service
          yield* controller.recover(ctx.params.sessionID).pipe(mapRecoverError)
          return { data: yield* detail(ctx.params.sessionID) }
        }),
      ),
  ),
)

const detail = (sessionID: Harness.Snapshot["sessionID"]) =>
  Effect.gen(function* () {
    const runtime = yield* HarnessRuntime.Service
    return yield* runtime.detail(sessionID).pipe(mapReadError)
  })

const snapshot = (sessionID: Harness.Snapshot["sessionID"]) =>
  Effect.gen(function* () {
    const runtime = yield* HarnessRuntime.Service
    return yield* runtime.snapshot(sessionID).pipe(mapReadError)
  })

const replay = (sessionID: Harness.Snapshot["sessionID"], after?: Harness.ReplayCursor, limit?: number) =>
  Effect.gen(function* () {
    const runtime = yield* HarnessRuntime.Service
    return yield* runtime
      .replay({ sessionID, ...(after === undefined ? {} : { after }), ...(limit === undefined ? {} : { limit }) })
      .pipe(mapReadError)
  })

const requireHarness = (sessionID: Harness.Snapshot["sessionID"]) =>
  Effect.gen(function* () {
    const runtime = yield* HarnessRuntime.Service
    return yield* runtime.validate(sessionID).pipe(mapReadError)
  })

const mapRunError = <A>(effect: Effect.Effect<A, HarnessController.RunError>) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessController.CommandUnavailable": () => unavailable("The configured harness command is unavailable."),
      "HarnessController.DispatchIndeterminate": () =>
        unavailable("Harness delivery is uncertain and requires recovery before another run."),
      "HarnessController.LiveBridgeUnavailable": () =>
        unavailable("No live server-owned harness process is available."),
      "HarnessController.RecoveryUnavailable": () => unavailable("Harness recovery is not available for this session."),
      "HarnessController.RunConflict": (error) =>
        new ConflictError({
          resource: error.runID,
          message: "That harness run ID is already bound to different work.",
        }),
      "HarnessController.UnboundSession": () => unavailable("Harness session binding is unavailable."),
      "HarnessExecution.ActiveRunConflict": (error) =>
        new ConflictError({
          resource: error.requestedRunID,
          message: "A harness run is already active for this session.",
        }),
      "HarnessExecution.ProviderMismatch": () =>
        unavailable("Harness provider binding is inconsistent for this session."),
      "HarnessExecution.UnboundSession": () => unavailable("Harness session binding is unavailable."),
      "HarnessProcess.Failure": () => unavailable("The server-owned harness process is unavailable."),
    }),
  )

const mapSteerError = <A>(effect: Effect.Effect<A, HarnessController.SteerError>) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessController.DispatchIndeterminate": () =>
        unavailable("Harness delivery is uncertain and requires recovery before more input."),
      "HarnessController.LiveBridgeUnavailable": () =>
        unavailable("No live server-owned harness process is available."),
      "HarnessController.UnboundSession": () => unavailable("Harness session binding is unavailable."),
    }),
  )

const mapInterruptError = <A>(effect: Effect.Effect<A, HarnessProcess.Failure>) =>
  effect.pipe(
    Effect.catchTag("HarnessProcess.Failure", () => unavailable("The server-owned harness process is unavailable.")),
  )

const mapRespondError = <A>(effect: Effect.Effect<A, HarnessController.RespondError>) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessController.DispatchIndeterminate": () =>
        unavailable("Harness response delivery is uncertain and requires recovery."),
      "HarnessController.InteractionConflict": (error) =>
        new ConflictError({
          resource: error.interactionID,
          message: "That harness interaction already has a different response.",
        }),
      "HarnessController.InteractionNotFound": () =>
        new InvalidRequestError({
          kind: "harness_interaction_not_found",
          message: "That harness interaction is no longer available.",
        }),
      "HarnessController.LiveBridgeUnavailable": () =>
        unavailable("No live server-owned harness process is available."),
      "HarnessController.UnboundSession": () => unavailable("Harness session binding is unavailable."),
    }),
  )

const mapRecoverError = <A>(effect: Effect.Effect<A, HarnessController.RecoverError>) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessController.RecoveryNotRequired": (error) =>
        new ConflictError({ resource: error.sessionID, message: "This harness session does not require recovery." }),
      "HarnessController.RecoveryUnavailable": () => unavailable("Harness recovery is not available for this session."),
      "HarnessController.UnboundSession": () => unavailable("Harness session binding is unavailable."),
    }),
  )

const unavailable = (message: string) => new ServiceUnavailableError({ service: "harness", message })

const mapCreateError = <A>(
  effect: Effect.Effect<
    A,
    | HarnessRuntime.WorkspaceUnsupported
    | HarnessRuntime.ProviderDisabled
    | HarnessRuntime.ProviderUnavailable
    | Session.NotFoundError
    | Session.ExecutionKindConflictError
  >,
) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessRuntime.WorkspaceUnsupported": () =>
        new InvalidRequestError({
          kind: "harness_workspace_unsupported",
          message: "Harness sessions support implicit local placement only.",
        }),
      "HarnessRuntime.ProviderDisabled": (error) =>
        new ServiceUnavailableError({
          service: "harness",
          message: `Harness provider is not enabled: ${error.provider}`,
        }),
      "HarnessRuntime.ProviderUnavailable": () =>
        new ServiceUnavailableError({
          service: "harness",
          message: "The configured harness provider is not ready.",
        }),
      "Session.NotFoundError": (error) =>
        new ConflictError({ resource: error.sessionID, message: `Session creation conflict: ${error.sessionID}` }),
      "Session.ExecutionKindConflict": (error) =>
        new ConflictError({
          resource: error.sessionID,
          message: `Session execution kind conflicts: ${error.sessionID}`,
        }),
    }),
  )

const mapReadError = <A>(
  effect: Effect.Effect<
    A,
    | HarnessRuntime.UnknownSession
    | HarnessRuntime.NativeSession
    | HarnessRuntime.UnboundSession
    | HarnessRuntime.ProviderBindingConflict
  >,
) =>
  effect.pipe(
    Effect.catchTags({
      "HarnessRuntime.UnknownSession": (error) => missingSession(error.sessionID),
      "HarnessRuntime.NativeSession": (error) =>
        new InvalidRequestError({
          kind: "harness_session_required",
          message: `This operation is available only to harness sessions: ${error.sessionID}`,
        }),
      "HarnessRuntime.UnboundSession": (error) =>
        new ServiceUnavailableError({
          service: "harness",
          message: `Harness binding is unavailable for session: ${error.sessionID}`,
        }),
      "HarnessRuntime.ProviderBindingConflict": (error) =>
        new ServiceUnavailableError({
          service: "harness",
          message: `Harness provider binding is inconsistent for session: ${error.sessionID}`,
        }),
    }),
  )

const missingSession = (sessionID: Harness.Snapshot["sessionID"]) =>
  new SessionNotFoundError({ sessionID, message: `Session not found: ${sessionID}` })
