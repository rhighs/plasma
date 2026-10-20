export * as HarnessController from "./controller.js"

import { Context, Effect, Layer, Schema } from "effect"
import { Harness } from "@supercode/schema/harness"
import type { Event } from "@supercode/schema/event"
import { SessionID } from "@supercode/schema/session-id"
import { NonNegativeInt } from "@supercode/schema/schema"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { Global } from "@supercode/util/global"
import { Hash } from "@supercode/util/hash"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { KeyedMutex } from "../effect/keyed-mutex.js"
import { Environment } from "../environment/index.js"
import { Location } from "../location.js"
import { HarnessConfig } from "./config.js"
import { HarnessContainedProcess } from "./contained-process.js"
import { HarnessExecution } from "./execution.js"
import { HarnessProfile } from "./profile.js"
import { HarnessProcess } from "./process.js"
import { HarnessProviders } from "./providers.js"
import { HarnessReadiness } from "./readiness.js"
import { ClaudeStream } from "./providers/claude/index.js"
import { CodexFrameDecoder } from "./providers/codex/framing.js"
import { CodexNormalizer, CodexProtocol, threadIDFromConversation } from "./providers/codex/normalizer.js"
import { HarnessStore } from "./store.js"

const encoder = new TextEncoder()

export class CommandUnavailable extends Schema.TaggedError<CommandUnavailable>()(
  "HarnessController.CommandUnavailable",
  {
    sessionID: SessionID,
    provider: Harness.Provider,
  },
) {}

/** A request reached a harness session with no owned process/control capability. */
export class LiveBridgeUnavailable extends Schema.TaggedError<LiveBridgeUnavailable>()(
  "HarnessController.LiveBridgeUnavailable",
  { sessionID: SessionID },
) {}

/** The server cannot prove whether a provider received the admitted input. */
export class DispatchIndeterminate extends Schema.TaggedError<DispatchIndeterminate>()(
  "HarnessController.DispatchIndeterminate",
  { sessionID: SessionID, runID: Harness.RunID },
) {}

export class RunConflict extends Schema.TaggedError<RunConflict>()("HarnessController.RunConflict", {
  sessionID: SessionID,
  runID: Harness.RunID,
}) {}

export class InteractionNotFound extends Schema.TaggedError<InteractionNotFound>()(
  "HarnessController.InteractionNotFound",
  {
    sessionID: SessionID,
    interactionID: Harness.InteractionID,
  },
) {}

export class InteractionConflict extends Schema.TaggedError<InteractionConflict>()(
  "HarnessController.InteractionConflict",
  {
    sessionID: SessionID,
    interactionID: Harness.InteractionID,
  },
) {}

export class RecoveryNotRequired extends Schema.TaggedError<RecoveryNotRequired>()(
  "HarnessController.RecoveryNotRequired",
  {
    sessionID: SessionID,
  },
) {}

/** Recovery is deliberately unavailable until a provider-specific reconciler proves it is safe. */
export class RecoveryUnavailable extends Schema.TaggedError<RecoveryUnavailable>()(
  "HarnessController.RecoveryUnavailable",
  {
    sessionID: SessionID,
  },
) {}

export class UnboundSession extends Schema.TaggedError<UnboundSession>()("HarnessController.UnboundSession", {
  sessionID: SessionID,
}) {}

export interface RunInput {
  readonly id?: Harness.RunID
  readonly text: string
}

export interface SteerInput {
  readonly id?: Harness.RunID
  readonly text: string
}

export interface ResponseInput {
  readonly outcome: "accepted" | "declined"
  /** Delivered only to the current owned provider process; it is never persisted in a public event. */
  readonly answer?: string
}

export interface LaunchInput {
  readonly sessionID: SessionID
  readonly launchID: Harness.LaunchID
  readonly runID: Harness.RunID
  readonly provider: Harness.Provider
  readonly text: string
  /** Present only when an acknowledged, ended launch left a safe conversation to resume. */
  readonly conversation?: Harness.ConversationInfo
  /** Immutable, redacted evidence captured before this owned launch begins. */
  readonly evidence?: Harness.LaunchEvidence
}

export interface EventPublisher {
  readonly publish: <D extends Event.Definition>(definition: D, data: Event.Data<D>) => Effect.Effect<void>
}

export interface Store {
  readonly binding: (sessionID: SessionID) => Effect.Effect<HarnessStore.Binding | undefined>
  readonly get: (sessionID: SessionID) => Effect.Effect<HarnessStore.Snapshot | undefined>
  readonly run: (runID: Harness.RunID) => Effect.Effect<HarnessStore.StoredRun | undefined>
}

/** Server-only command plus the public-safe proof captured from that same admission snapshot. */
export interface LaunchPlan {
  readonly command: HarnessContainedProcess.Command
  readonly evidence: Harness.LaunchEvidence
}

/**
 * Builds one immutable child command after durable admission. It is Core-only:
 * public clients never provide executable paths, argv, environment, or profiles.
 * The plain command branch preserves narrow test seams; the production path
 * returns a LaunchPlan so every real launch retains its probe evidence.
 */
export type CommandResolver = (
  input: LaunchInput,
) => Effect.Effect<HarnessContainedProcess.Command | LaunchPlan, CommandUnavailable>

/**
 * Builds the immutable server-owned child command for an admitted launch.
 * Malformed or unavailable profiles are deliberately indistinguishable from
 * other unavailable server configuration at this boundary; neither their path
 * nor credentials can enter an error, durable event, or client response.
 */
export function launchCommand(
  input: Pick<LaunchInput, "provider" | "conversation">,
  settings: HarnessConfig.Settings,
  cwd: string,
  profileDirectory: HarnessProfile.DirectoryValidator,
): Effect.Effect<HarnessContainedProcess.Command | undefined> {
  return Effect.gen(function* () {
    const selected = HarnessConfig.snapshot(settings, input.provider)
    if (!selected) return
    const profile = settings.providers[input.provider].profile
    if (profile !== undefined && !(yield* profileDirectory(profile))) return
    return Object.freeze({
      executable: selected.executable ?? input.provider,
      args: Object.freeze(input.provider === "codex" ? ["app-server"] : claudeArgs(input.conversation)),
      cwd,
      ...(selected.environment === undefined ? {} : { environment: selected.environment }),
    })
  })
}

/**
 * Builds a command and captures the version-qualified probe result from the
 * exact effective settings snapshot. A probe that cannot produce redacted
 * evidence is not eligible for a provider launch.
 */
export function launchPlan(
  input: Pick<LaunchInput, "provider" | "conversation">,
  settings: HarnessConfig.Settings,
  cwd: string,
  profileDirectory: HarnessProfile.DirectoryValidator,
  readiness: Pick<HarnessReadiness.Interface, "probe">,
): Effect.Effect<LaunchPlan | undefined> {
  return Effect.gen(function* () {
    const command = yield* launchCommand(input, settings, cwd, profileDirectory)
    if (!command) return
    const selected = HarnessConfig.snapshot(settings, input.provider)
    if (!selected) return
    const evidence = HarnessConfig.launchEvidence(
      selected,
      yield* readiness.probe({ provider: input.provider, executable: command.executable }),
    )
    if (!evidence) return
    return { command, evidence } satisfies LaunchPlan
  })
}

/**
 * An injectable process seam lets tests drive the private bridge without ever
 * starting an executable. The normal implementation is HarnessContainedProcess.
 */
export type ProcessFactory = (input: {
  readonly command: (input: HarnessProcess.Input) => HarnessContainedProcess.Command
  readonly bridge: HarnessContainedProcess.Bridge
}) => Effect.Effect<HarnessProcess.Interface>

/** An explicit recovery implementation may reconcile a known provider conversation; it never replays input. */
export interface Recovery {
  readonly reconcile: (input: {
    readonly sessionID: SessionID
    readonly provider: Harness.Provider
    readonly conversation?: Harness.ConversationInfo
  }) => Effect.Effect<void, RecoveryUnavailable>
}

export interface Dependencies {
  readonly store: Store
  readonly events: EventPublisher
  readonly command: CommandResolver
  readonly process?: ProcessFactory
  readonly recovery?: Recovery
}

export type RunError =
  | CommandUnavailable
  | DispatchIndeterminate
  | LiveBridgeUnavailable
  | RecoveryUnavailable
  | RunConflict
  | UnboundSession
  | HarnessExecution.ActiveRunConflict
  | HarnessExecution.ProviderMismatch
  | HarnessExecution.UnboundSession
  | HarnessProcess.Failure

export type SteerError = DispatchIndeterminate | LiveBridgeUnavailable | UnboundSession

export type RespondError =
  | DispatchIndeterminate
  | InteractionConflict
  | InteractionNotFound
  | LiveBridgeUnavailable
  | UnboundSession

export type RecoverError = RecoveryNotRequired | RecoveryUnavailable | UnboundSession

export type RemoveError = HarnessProcess.Failure | LiveBridgeUnavailable | RecoveryUnavailable | UnboundSession

export interface RemoveInput<E = never, R = never> {
  readonly sessionID: SessionID
  /** Called only after owned process observation has reached a removable idle state. */
  readonly finalize: () => Effect.Effect<void, E, R>
}

export interface Interface {
  readonly run: (input: { readonly sessionID: SessionID } & RunInput) => Effect.Effect<Harness.Run, RunError>
  readonly steer: (input: { readonly sessionID: SessionID } & SteerInput) => Effect.Effect<boolean, SteerError>
  readonly interrupt: (sessionID: SessionID) => Effect.Effect<boolean, HarnessProcess.Failure>
  readonly respond: (
    input: { readonly sessionID: SessionID; readonly interactionID: Harness.InteractionID } & ResponseInput,
  ) => Effect.Effect<Harness.InteractionState, RespondError>
  readonly recover: (sessionID: SessionID) => Effect.Effect<void, RecoverError>
  /** Stops the owned process, then holds admission closed while the caller deletes durable records. */
  readonly remove: <E, R>(input: RemoveInput<E, R>) => Effect.Effect<void, RemoveError | E, R>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessController") {}

interface LiveLaunch {
  readonly input: LaunchInput
  readonly command: HarnessContainedProcess.Command
  readonly interactions: Map<Harness.InteractionID, InteractionCorrelation>
  readonly codex?: CodexLive
  readonly claude?: ClaudeLive
  control?: HarnessContainedProcess.Control
  dispatch: Harness.Run["dispatch"]
  terminalized: boolean
  indeterminate: boolean
  terminalizing: boolean
}

interface CodexLive {
  readonly decoder: CodexFrameDecoder
  readonly normalizer: CodexNormalizer
  readonly text: TextDecoder
  readonly pending: Map<string | number, "initialize" | "thread" | "turn" | "steer">
  readonly resumeThreadID?: string
  nextRequestID: number
}

interface ClaudeLive {
  readonly parser: ClaudeStream.Parser
  readonly text: TextDecoder
}

type InteractionCorrelation =
  | { readonly provider: "codex"; readonly requestID: string | number }
  | { readonly provider: "claude"; readonly requestID: string }

/**
 * Dedicated server-owned harness coordinator. It knows no native Session runner
 * APIs and its only provider write capability is the private contained-process
 * bridge registered for an admitted launch.
 */
export const make = (dependencies: Dependencies) =>
  Effect.gen(function* () {
    const locks = KeyedMutex.makeUnsafe<SessionID>()
    const runLocks = KeyedMutex.makeUnsafe<Harness.RunID>()
    const launches = new Map<SessionID, LiveLaunch>()
    // Closes the gap between stopping a child and the caller's durable session deletion.
    const removals = new Set<SessionID>()

    const state = (input: HarnessProcess.Input) => {
      const current = launches.get(input.sessionID)
      if (!current || current.input.launchID !== input.launchID) return
      return current
    }

    const publish = <D extends Event.Definition>(definition: D, data: Event.Data<D>) =>
      dependencies.events.publish(definition, data)

    const release = (launch: LiveLaunch) =>
      Effect.sync(() => {
        if (launches.get(launch.input.sessionID) === launch) launches.delete(launch.input.sessionID)
      })

    const cancelPendingInteractions = (launch: LiveLaunch) =>
      dependencies.store.get(launch.input.sessionID).pipe(
        Effect.flatMap((snapshot) =>
          Effect.forEach(
            snapshot?.interactions.filter(
              (interaction) => interaction.runID === launch.input.runID && interaction.status === "pending",
            ) ?? [],
            (interaction) =>
              publish(Harness.Event.Interaction.Cancelled, {
                sessionID: launch.input.sessionID,
                interactionID: interaction.id,
              }).pipe(
                Effect.andThen(
                  Effect.sync(() => {
                    launch.interactions.delete(interaction.id)
                  }),
                ),
              ),
            { discard: true },
          ),
        ),
      )

    const markIndeterminate = (launch: LiveLaunch) => {
      if (launch.indeterminate) return Effect.void
      launch.indeterminate = true
      launch.terminalizing = true
      return cancelPendingInteractions(launch).pipe(
        Effect.andThen(
          publish(Harness.Event.Run.DispatchIndeterminate, {
            sessionID: launch.input.sessionID,
            launchID: launch.input.launchID,
            runID: launch.input.runID,
            reason: "The server could not determine whether the harness input reached the provider.",
          }),
        ),
        Effect.andThen(
          publish(Harness.Event.Launch.RecoveryRequired, {
            sessionID: launch.input.sessionID,
            launchID: launch.input.launchID,
            reason: "The server could not determine whether the harness input reached the provider.",
          }),
        ),
      )
    }

    const write = (launch: LiveLaunch, value: Record<string, unknown>) => {
      if (!launch.control) return Effect.fail(new Error("No owned harness process control is available."))
      return launch.control.write(encoder.encode(`${JSON.stringify(value)}\n`))
    }

    const publishFacts = (launch: LiveLaunch, facts: readonly HarnessProviders.Fact[]) =>
      Effect.forEach(
        facts,
        (fact) => {
          if (fact.event === Harness.Event.Run.DispatchAcknowledged) launch.dispatch = "acknowledged"
          if (fact.event === Harness.Event.Run.Terminalized) {
            if (launch.terminalized) return Effect.void
            launch.terminalizing = true
            const terminal = fact.data as Event.Data<typeof Harness.Event.Run.Terminalized>
            return cancelPendingInteractions(launch).pipe(
              Effect.andThen(
                Effect.sync(() => {
                  launch.terminalized = true
                }),
              ),
              Effect.andThen(publish(Harness.Event.Run.Terminalized, terminal)),
              // Provider protocols may remain resident after a completed turn. Close the owned child
              // after the durable result is visible so another run can be admitted for this Session.
              Effect.andThen(execution.finish(launch.input.sessionID, terminal.status)),
              Effect.asVoid,
            )
          }
          if (fact.event === Harness.Event.Interaction.Cancelled)
            launch.interactions.delete(
              (fact.data as Event.Data<typeof Harness.Event.Interaction.Cancelled>).interactionID,
            )
          return publish(fact.event, fact.data)
        },
        { discard: true },
      )

    const acknowledge = (launch: LiveLaunch) => {
      if (launch.dispatch !== "intended") return Effect.void
      launch.dispatch = "acknowledged"
      return publish(Harness.Event.Run.DispatchAcknowledged, {
        sessionID: launch.input.sessionID,
        launchID: launch.input.launchID,
        runID: launch.input.runID,
      })
    }

    const codexRequest = (
      launch: LiveLaunch,
      method: string,
      params: Record<string, unknown>,
      pending: CodexLive["pending"] extends Map<unknown, infer Value> ? Value : never,
    ) => {
      const codex = launch.codex
      if (!codex) return Effect.fail(new Error("Codex bridge is unavailable."))
      const id = codex.nextRequestID
      codex.nextRequestID += 1
      codex.pending.set(id, pending)
      return write(launch, { id, method, params }).pipe(
        Effect.tapError(() =>
          Effect.sync(() => {
            codex.pending.delete(id)
          }),
        ),
      )
    }

    const codexNotification = (launch: LiveLaunch, method: string, params?: Record<string, unknown>) =>
      write(launch, { method, ...(params === undefined ? {} : { params }) })

    const startCodexThread = (launch: LiveLaunch) =>
      codexRequest(
        launch,
        launch.codex?.resumeThreadID === undefined ? "thread/start" : "thread/resume",
        {
          ...(launch.codex?.resumeThreadID === undefined ? {} : { threadId: launch.codex.resumeThreadID }),
          cwd: launch.command.cwd,
          approvalPolicy: "untrusted",
          sandbox: "workspace-write",
          sandboxPolicy: { type: "workspaceWrite" },
          approvalsReviewer: "user",
        },
        "thread",
      )

    const startCodexTurn = (launch: LiveLaunch, threadID: string) =>
      codexRequest(
        launch,
        "turn/start",
        {
          threadId: threadID,
          input: [{ type: "text", text: launch.input.text }],
          approvalPolicy: "untrusted",
          approvalsReviewer: "user",
          sandboxPolicy: { type: "workspaceWrite" },
        },
        "turn",
      )

    const dispatch = (launch: LiveLaunch) => {
      if (launch.input.provider === "claude") {
        return write(launch, claudeUser(launch.input.text))
      }
      return codexRequest(
        launch,
        "initialize",
        {
          clientInfo: { name: "supercode", title: "Supercode", version: "0.1.0" },
          capabilities: { experimentalApi: true },
        },
        "initialize",
      )
    }

    const respond = (launch: LiveLaunch, correlation: InteractionCorrelation, input: ResponseInput) => {
      if (correlation.provider === "codex") {
        return write(launch, {
          id: correlation.requestID,
          result:
            input.outcome === "accepted"
              ? { approved: true, ...(input.answer === undefined ? {} : { answer: input.answer }) }
              : { approved: false },
        })
      }
      return write(launch, {
        type: "control_response",
        response: {
          subtype: "success",
          request_id: correlation.requestID,
          response:
            input.outcome === "accepted"
              ? { behavior: "allow", ...(input.answer === undefined ? {} : { answer: input.answer }) }
              : { behavior: "deny", message: "The operator declined the request." },
        },
      })
    }

    const steer = (launch: LiveLaunch, text: string) => {
      if (launch.input.provider === "claude") return write(launch, claudeUser(text)).pipe(Effect.as(true))
      const codex = launch.codex
      const snapshot = codex?.normalizer.snapshot()
      if (!codex || !snapshot?.threadID || !snapshot.turnID) return Effect.succeed(false)
      return codexRequest(
        launch,
        "turn/steer",
        {
          threadId: snapshot.threadID,
          expectedTurnId: snapshot.turnID,
          input: [{ type: "text", text }],
        },
        "steer",
      ).pipe(Effect.as(true))
    }

    const recordCodex = (launch: LiveLaunch, result: ReturnType<CodexNormalizer["normalize"]>) =>
      publishFacts(launch, HarnessProviders.codexFacts(result.facts)).pipe(
        Effect.andThen(
          Effect.sync(() => {
            if (!result.correlation || launch.terminalizing) return
            launch.interactions.set(result.correlation.interactionID, {
              provider: "codex",
              requestID: result.correlation.providerRequestID,
            })
          }),
        ),
      )

    const handleCodexResponse = (
      launch: LiveLaunch,
      frame: { readonly id: string | number; readonly result?: unknown; readonly error?: unknown },
    ) => {
      const codex = launch.codex
      if (!codex) return Effect.void
      const pending = codex.pending.get(frame.id)
      if (!pending) return Effect.void
      codex.pending.delete(frame.id)
      if (frame.error !== undefined) return markIndeterminate(launch)
      if (pending === "initialize") {
        return codexNotification(launch, "initialized").pipe(Effect.andThen(startCodexThread(launch)))
      }
      if (pending === "thread") {
        const threadID = threadIDFrom(frame.result) ?? codex.resumeThreadID
        if (!threadID) return markIndeterminate(launch)
        if (codex.resumeThreadID !== undefined && threadID !== codex.resumeThreadID) return markIndeterminate(launch)
        return recordCodex(launch, codex.normalizer.observeThread(threadID)).pipe(
          Effect.andThen(startCodexTurn(launch, threadID)),
        )
      }
      if (pending === "turn") return recordCodex(launch, codex.normalizer.acknowledgeTurn(turnIDFrom(frame.result)))
      return Effect.void
    }

    const handleCodexOutput = (launch: LiveLaunch, bytes: Uint8Array) => {
      if (launch.indeterminate || launch.terminalizing) return Effect.void
      const codex = launch.codex
      if (!codex) return Effect.void
      const frames = codex.decoder.push(codex.text.decode(bytes, { stream: true }))
      return Effect.forEach(
        frames,
        (frame) => {
          if (frame.kind === "invalid") return Effect.void
          if (frame.kind === "response") return handleCodexResponse(launch, frame)
          return recordCodex(launch, codex.normalizer.normalize(frame))
        },
        { discard: true },
      ).pipe(Effect.catch(() => markIndeterminate(launch)))
    }

    const handleClaudeOutput = (launch: LiveLaunch, bytes: Uint8Array) => {
      if (launch.indeterminate || launch.terminalizing) return Effect.void
      const claude = launch.claude
      if (!claude) return Effect.void
      const result = claude.parser.push(claude.text.decode(bytes, { stream: true }))
      if (result.issues.some((issue) => issue.kind === "conversation-mismatch")) return markIndeterminate(launch)
      return (result.facts.length > 0 || result.controls.length > 0 ? acknowledge(launch) : Effect.void).pipe(
        Effect.andThen(
          publishFacts(
            launch,
            HarnessProviders.claudeFacts(
              { sessionID: launch.input.sessionID, runID: launch.input.runID },
              result.facts,
            ),
          ),
        ),
        Effect.andThen(
          Effect.suspend(() => {
            if (launch.terminalizing) return Effect.void
            return Effect.forEach(
              result.controls,
              (control) => {
                if (control.type === "interaction") {
                  return Effect.sync(() => {
                    launch.interactions.set(control.interactionID, { provider: "claude", requestID: control.requestID })
                  })
                }
                return write(launch, {
                  type: "control_response",
                  response: { subtype: "success", request_id: control.requestID, response: {} },
                })
              },
              { discard: true },
            )
          }),
        ),
        Effect.catch(() => markIndeterminate(launch)),
      )
    }

    const bridge: HarnessContainedProcess.Bridge = {
      started: (input, control) =>
        Effect.sync(() => {
          const launch = state(input)
          if (launch) launch.control = control
        }),
      output: (input, output) =>
        locks.withLock(input.sessionID)(
          Effect.suspend(() => {
            const launch = state(input)
            if (!launch || output.stream !== "stdout") return Effect.void
            return launch.input.provider === "codex"
              ? handleCodexOutput(launch, output.bytes)
              : handleClaudeOutput(launch, output.bytes)
          }),
        ),
    }

    const command = (input: HarnessProcess.Input) => {
      const launch = state(input)
      if (!launch) throw new Error("Harness process was not admitted.")
      return launch.command
    }

    const process = yield* dependencies.process
      ? dependencies.process({
          command,
          bridge,
        })
      : HarnessContainedProcess.make({
          command,
          bridge,
        })

    const execution = yield* HarnessExecution.make({
      store: dependencies.store,
      process,
      events: {
        launchAdmitted: (input) => publish(Harness.Event.Launch.Admitted, input),
        runAdmitted: (input) => publish(Harness.Event.Run.Admitted, input),
        runTerminalized: (input) => {
          const launch = launches.get(input.sessionID)
          if (!launch || launch.input.runID !== input.runID) return publish(Harness.Event.Run.Terminalized, input)
          launch.terminalizing = true
          const terminalize = Effect.suspend(() => {
            if (launch.indeterminate || launch.terminalized) return Effect.void
            if (launch.dispatch === "intended" && input.status !== "interrupted") return markIndeterminate(launch)
            launch.terminalized = true
            return cancelPendingInteractions(launch).pipe(
              Effect.andThen(publish(Harness.Event.Run.Terminalized, input)),
            )
          })
          if (!launch.control) return terminalize
          return locks.withLock(input.sessionID)(terminalize)
        },
        launchEnded: (input) => {
          const launch = launches.get(input.sessionID)
          if (launch?.input.launchID !== input.launchID) return publish(Harness.Event.Launch.Ended, input)
          launch.terminalizing = true
          const end = cancelPendingInteractions(launch).pipe(
            Effect.andThen(
              launch.indeterminate
                ? release(launch)
                : publish(Harness.Event.Launch.Ended, input).pipe(Effect.ensuring(release(launch))),
            ),
          )
          if (!launch.control) return end
          return locks.withLock(input.sessionID)(end)
        },
        recoveryRequired: (input) => {
          const launch = launches.get(input.sessionID)
          if (launch?.input.launchID !== input.launchID) return publish(Harness.Event.Launch.RecoveryRequired, input)
          launch.indeterminate = true
          launch.terminalizing = true
          const recover = cancelPendingInteractions(launch).pipe(
            Effect.andThen(publish(Harness.Event.Launch.RecoveryRequired, input)),
            Effect.ensuring(release(launch)),
          )
          if (!launch.control) return recover
          return locks.withLock(input.sessionID)(recover)
        },
      },
    })

    const requireBinding = (sessionID: SessionID) =>
      dependencies.store
        .binding(sessionID)
        .pipe(
          Effect.flatMap((binding) =>
            binding === undefined ? Effect.fail(new UnboundSession({ sessionID })) : Effect.succeed(binding),
          ),
        )

    const run = (input: { readonly sessionID: SessionID } & RunInput) => {
      const runID = input.id ?? newRunID()
      return runLocks.withLock(runID)(
        locks.withLock(input.sessionID)(
          Effect.gen(function* () {
            const binding = yield* requireBinding(input.sessionID)
            if (removals.has(input.sessionID)) return yield* new RunConflict({ sessionID: input.sessionID, runID })
            const admitted = yield* dependencies.store.run(runID)
            if (admitted) {
              if (admitted.sessionID === input.sessionID && admitted.run.text === input.text) return admitted.run
              return yield* new RunConflict({ sessionID: input.sessionID, runID })
            }
            if (launches.has(input.sessionID)) return yield* new RunConflict({ sessionID: input.sessionID, runID })
            const snapshot = yield* dependencies.store.get(input.sessionID)
            if (snapshot?.lifecycle === "recovery-required")
              return yield* new RecoveryUnavailable({ sessionID: input.sessionID })
            if (snapshot && snapshot.lifecycle !== "ready" && snapshot.lifecycle !== "settled") {
              return yield* new RunConflict({ sessionID: input.sessionID, runID })
            }
            const conversation = settledConversation(snapshot, binding.provider)
            const resumeThreadID =
              conversation?.provider === "codex" ? threadIDFromConversation(conversation) : undefined
            const resumeSessionID =
              conversation?.provider === "claude" ? ClaudeStream.sessionIDFromConversation(conversation) : undefined
            if (
              conversation !== undefined &&
              ((binding.provider === "codex" && resumeThreadID === undefined) ||
                (binding.provider === "claude" && resumeSessionID === undefined))
            ) {
              return yield* new RecoveryUnavailable({ sessionID: input.sessionID })
            }
            const launchInput: LaunchInput = {
              sessionID: input.sessionID,
              launchID: newLaunchID(),
              runID,
              provider: binding.provider,
              text: input.text,
              ...(conversation === undefined ? {} : { conversation }),
            }
            const resolved = yield* dependencies.command(launchInput)
            const admittedInput = "command" in resolved ? { ...launchInput, evidence: resolved.evidence } : launchInput
            const launch: LiveLaunch = {
              input: admittedInput,
              command: "command" in resolved ? resolved.command : resolved,
              interactions: new Map(),
              ...(binding.provider === "codex"
                ? {
                    codex: {
                      decoder: new CodexFrameDecoder(),
                      normalizer: new CodexNormalizer({
                        sessionID: launchInput.sessionID,
                        launchID: launchInput.launchID,
                        runID: launchInput.runID,
                        protocol: CodexProtocol.v2,
                        ...(resumeThreadID === undefined ? {} : { threadID: resumeThreadID, conversationKnown: true }),
                        nextTranscriptOrdinal: NonNegativeInt.make(0),
                      }),
                      text: new TextDecoder(),
                      pending: new Map(),
                      ...(resumeThreadID === undefined ? {} : { resumeThreadID }),
                      nextRequestID: 1,
                    },
                  }
                : {
                    claude: {
                      parser: ClaudeStream.create({
                        protocolVersion: ClaudeStream.protocolVersion,
                        launchID: launchInput.launchID,
                        runID: launchInput.runID,
                        ...(resumeSessionID === undefined ? {} : { expectedSessionID: resumeSessionID }),
                        ids: {
                          interaction: (requestID) =>
                            Harness.InteractionID.make(`hint_claude_${idPart(runID)}_${idPart(requestID)}`),
                          work: (workID) => Harness.WorkID.make(`hwork_claude_${idPart(runID)}_${idPart(workID)}`),
                        },
                      }),
                      text: new TextDecoder(),
                    },
                  }),
              dispatch: "admitted",
              terminalized: false,
              indeterminate: false,
              terminalizing: false,
            }
            launches.set(input.sessionID, launch)
            yield* execution.launch(launch.input).pipe(Effect.tapError(() => release(launch)))
            if (!launch.control) {
              yield* markIndeterminate(launch)
              yield* execution.interrupt(input.sessionID).pipe(Effect.ignore)
              return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
            }
            launch.dispatch = "intended"
            yield* publish(Harness.Event.Run.DispatchIntended, {
              sessionID: input.sessionID,
              launchID: launchInput.launchID,
              runID,
            })
            yield* dispatch(launch).pipe(
              Effect.catch(() =>
                markIndeterminate(launch).pipe(
                  Effect.andThen(Effect.fail(new DispatchIndeterminate({ sessionID: input.sessionID, runID }))),
                ),
              ),
            )
            return {
              id: runID,
              launchID: launchInput.launchID,
              text: input.text,
              dispatch: "intended",
            } satisfies Harness.Run
          }),
        ),
      )
    }

    const steerRun = (input: { readonly sessionID: SessionID } & SteerInput) =>
      locks.withLock(input.sessionID)(
        Effect.gen(function* () {
          yield* requireBinding(input.sessionID)
          const launch = launches.get(input.sessionID)
          if (!launch) return false
          if (input.id !== undefined && input.id !== launch.input.runID) return false
          if (launch.terminalizing) return false
          if (!supports(launch, "steer")) return false
          if (!launch.control) return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
          return yield* steer(launch, input.text).pipe(
            Effect.catch(() =>
              markIndeterminate(launch).pipe(
                Effect.andThen(
                  Effect.fail(new DispatchIndeterminate({ sessionID: input.sessionID, runID: launch.input.runID })),
                ),
              ),
            ),
          )
        }),
      )

    const respondToInteraction = (
      input: {
        readonly sessionID: SessionID
        readonly interactionID: Harness.InteractionID
      } & ResponseInput,
    ) =>
      locks.withLock(input.sessionID)(
        Effect.gen(function* () {
          yield* requireBinding(input.sessionID)
          const snapshot = yield* dependencies.store.get(input.sessionID)
          const interaction = snapshot?.interactions.find((entry) => entry.id === input.interactionID)
          if (!interaction) return yield* new InteractionNotFound(input)
          const responseFingerprint = interactionResponseFingerprint(input)
          if (interaction.status === "settled") {
            if (interaction.outcome === input.outcome && interaction.responseFingerprint === responseFingerprint)
              return publicInteractionState(interaction)
            return yield* new InteractionConflict(input)
          }
          if (interaction.status !== "pending") return yield* new InteractionConflict(input)
          const launch = launches.get(input.sessionID)
          const correlation = launch?.interactions.get(input.interactionID)
          if (launch?.terminalizing) return yield* new InteractionConflict(input)
          if (!launch || !correlation || launch.input.runID !== interaction.runID) {
            return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
          }
          if (!supports(launch, "interaction-response")) {
            return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
          }
          const settled = publicInteractionState({ ...interaction, status: "settled", outcome: input.outcome })
          // A response write may fail after reaching the provider, so settle durably before it begins.
          yield* publish(Harness.Event.Interaction.Settled, {
            sessionID: input.sessionID,
            interactionID: input.interactionID,
            outcome: input.outcome,
            responseFingerprint,
          })
          yield* publish(Harness.Event.Interaction.Resolved, {
            sessionID: input.sessionID,
            interactionID: input.interactionID,
            outcome: input.outcome,
          })
          yield* respond(launch, correlation, input).pipe(
            Effect.catch(() =>
              markIndeterminate(launch).pipe(
                Effect.andThen(
                  Effect.fail(new DispatchIndeterminate({ sessionID: input.sessionID, runID: launch.input.runID })),
                ),
              ),
            ),
          )
          launch.interactions.delete(input.interactionID)
          return settled
        }),
      )

    const recover = (sessionID: SessionID) =>
      locks.withLock(sessionID)(
        Effect.gen(function* () {
          const binding = yield* requireBinding(sessionID)
          if (removals.has(sessionID)) return yield* new RecoveryUnavailable({ sessionID })
          const snapshot = yield* dependencies.store.get(sessionID)
          if (snapshot?.lifecycle !== "recovery-required") return yield* new RecoveryNotRequired({ sessionID })
          if (yield* execution.isActive(sessionID)) return yield* new RecoveryUnavailable({ sessionID })
          if (!dependencies.recovery) return yield* new RecoveryUnavailable({ sessionID })
          yield* dependencies.recovery.reconcile({
            sessionID,
            provider: binding.provider,
            ...(snapshot.conversation === undefined ? {} : { conversation: snapshot.conversation }),
          })
        }),
      )

    const interrupt = (sessionID: SessionID) =>
      locks
        .withLock(sessionID)(
          Effect.sync(() => {
            const launch = launches.get(sessionID)
            if (launch) launch.terminalizing = true
          }),
        )
        .pipe(Effect.andThen(execution.interrupt(sessionID)))

    const remove = <E, R>(input: RemoveInput<E, R>) =>
      Effect.gen(function* () {
        const active = yield* locks.withLock(input.sessionID)(
          Effect.gen(function* () {
            yield* requireBinding(input.sessionID)
            if (removals.has(input.sessionID)) return yield* new RecoveryUnavailable({ sessionID: input.sessionID })
            const snapshot = yield* dependencies.store.get(input.sessionID)
            const launch = launches.get(input.sessionID)
            if (
              snapshot?.lifecycle === "recovery-required" ||
              snapshot?.launch?.status === "recovery-required" ||
              launch?.indeterminate ||
              (yield* execution.isRecoveryRequired(input.sessionID))
            ) {
              return yield* new RecoveryUnavailable({ sessionID: input.sessionID })
            }
            const active = yield* execution.isActive(input.sessionID)
            if (!active) {
              if (
                launch ||
                (snapshot !== undefined && snapshot.lifecycle !== "ready" && snapshot.lifecycle !== "settled")
              ) {
                return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
              }
              removals.add(input.sessionID)
              return false
            }
            removals.add(input.sessionID)
            if (launch) launch.terminalizing = true
            return true
          }),
        )
        if (active) {
          yield* execution.interrupt(input.sessionID)
          yield* execution.awaitIdle(input.sessionID)
        }
        yield* locks.withLock(input.sessionID)(
          Effect.gen(function* () {
            const snapshot = yield* dependencies.store.get(input.sessionID)
            if (
              snapshot?.lifecycle === "recovery-required" ||
              snapshot?.launch?.status === "recovery-required" ||
              launches.get(input.sessionID)?.indeterminate ||
              (yield* execution.isRecoveryRequired(input.sessionID))
            ) {
              return yield* new RecoveryUnavailable({ sessionID: input.sessionID })
            }
            if (
              (yield* execution.isActive(input.sessionID)) ||
              launches.has(input.sessionID) ||
              (snapshot !== undefined && snapshot.lifecycle !== "ready" && snapshot.lifecycle !== "settled")
            ) {
              return yield* new LiveBridgeUnavailable({ sessionID: input.sessionID })
            }
            yield* input.finalize()
          }),
        )
      }).pipe(Effect.ensuring(Effect.sync(() => removals.delete(input.sessionID))))

    return {
      run,
      steer: steerRun,
      interrupt,
      respond: respondToInteraction,
      recover,
      remove,
    } satisfies Interface
  })

function settledConversation(
  snapshot: HarnessStore.Snapshot | undefined,
  provider: Harness.Provider,
): Harness.ConversationInfo | undefined {
  if (
    snapshot?.lifecycle !== "settled" ||
    snapshot.freshness !== "fresh" ||
    snapshot.conversation?.provider !== provider ||
    snapshot.launch?.status !== "ended" ||
    snapshot.run?.dispatch !== "acknowledged" ||
    snapshot.run.status === undefined
  ) {
    return
  }
  return snapshot.conversation
}

function interactionResponseFingerprint(input: ResponseInput) {
  return Harness.InteractionResponseFingerprint.make(
    Hash.sha256(
      JSON.stringify({
        outcome: input.outcome,
        ...(input.outcome === "accepted" && input.answer !== undefined ? { answer: input.answer } : {}),
      }),
    ),
  )
}

function publicInteractionState(input: HarnessStore.Interaction): Harness.InteractionState {
  return {
    id: input.id,
    runID: input.runID,
    kind: input.kind,
    prompt: input.prompt,
    status: input.status,
    ...(input.outcome === undefined ? {} : { outcome: input.outcome }),
  }
}

export function claudeArgs(conversation?: Harness.ConversationInfo): string[] {
  const resume = conversation === undefined ? undefined : ClaudeStream.sessionIDFromConversation(conversation)
  return [
    "--print",
    "--output-format",
    "stream-json",
    "--verbose",
    "--input-format",
    "stream-json",
    "--permission-prompt-tool",
    "stdio",
    "--include-partial-messages",
    ...(resume === undefined ? [] : ["--resume", resume]),
  ]
}

function claudeUser(text: string): Record<string, unknown> {
  return {
    type: "user",
    session_id: "",
    parent_tool_use_id: null,
    message: { role: "user", content: [{ type: "text", text }] },
  }
}

function threadIDFrom(value: unknown): string | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return
  const thread = (value as Record<string, unknown>).thread
  if (!thread || typeof thread !== "object" || Array.isArray(thread)) return
  const id = (thread as Record<string, unknown>).id
  return typeof id === "string" && id.trim() ? id : undefined
}

function turnIDFrom(value: unknown): string | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return
  const turn = (value as Record<string, unknown>).turn
  if (!turn || typeof turn !== "object" || Array.isArray(turn)) return
  const id = (turn as Record<string, unknown>).id
  return typeof id === "string" && id.trim() ? id : undefined
}

function idPart(value: string): string {
  return encodeURIComponent(value).replaceAll("%", "_")
}

/** Evidence-less launch inputs are legacy/test seams; new admitted launches must qualify the exact control. */
function supports(launch: LiveLaunch, capability: Harness.ProtocolCapability) {
  return launch.input.evidence?.capabilities.includes(capability) ?? true
}

function newLaunchID() {
  return Harness.LaunchID.make(`hlaunch_${crypto.randomUUID().replaceAll("-", "")}`)
}

function newRunID() {
  return Harness.RunID.make(`hrun_${crypto.randomUUID().replaceAll("-", "")}`)
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const config = yield* Config.Service
    const global = yield* Global.Service
    const profileDirectory = HarnessProfile.directoryValidator((yield* Environment.Service).files)
    const location = yield* Location.Service
    const bus = yield* Bus.Service
    const readiness = yield* HarnessReadiness.Service
    return Service.of(
      yield* make({
        store: yield* HarnessStore.Service,
        events: { publish: (definition, data) => bus.publish(definition, data).pipe(Effect.asVoid) },
        command: (input) =>
          Effect.gen(function* () {
            if (location.workspaceID !== undefined) return yield* new CommandUnavailable(input)
            const settings = HarnessConfig.resolve(yield* config.entries(), {
              serverConfigDirectory: global.config,
            })
            const plan = yield* launchPlan(input, settings, location.directory, profileDirectory, readiness)
            if (!plan) return yield* new CommandUnavailable(input)
            return plan
          }),
      }),
    )
  }),
)

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [Bus.node, Config.node, Environment.node, Global.node, HarnessReadiness.node, HarnessStore.node, Location.node],
})
