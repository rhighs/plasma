export * as HarnessRuntime from "./runtime.js"

import { Cache, Context, Duration, Effect, Layer, Schema } from "effect"
import { Harness } from "@supercode/schema/harness"
import { WorkspaceID } from "@supercode/schema/workspace-id"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { Global } from "@supercode/util/global"
import { Config } from "../config.js"
import { Environment } from "../environment/index.js"
import { Location } from "../location.js"
import { Session } from "../session.js"
import { HarnessConfig } from "./config.js"
import { HarnessProfile } from "./profile.js"
import { HarnessReadiness } from "./readiness.js"
import { HarnessStore } from "./store.js"

const providers = ["codex", "claude"] as const satisfies readonly Harness.Provider[]
const readinessTTL = Duration.seconds(30)
const readinessCacheCapacity = 16

export class WorkspaceUnsupported extends Schema.TaggedError<WorkspaceUnsupported>()(
  "HarnessRuntime.WorkspaceUnsupported",
  {
    workspaceID: WorkspaceID,
  },
) {}

export class ProviderDisabled extends Schema.TaggedError<ProviderDisabled>()("HarnessRuntime.ProviderDisabled", {
  provider: Harness.Provider,
}) {}

export class ProviderUnavailable extends Schema.TaggedError<ProviderUnavailable>()(
  "HarnessRuntime.ProviderUnavailable",
  {
    provider: Harness.Provider,
  },
) {}

export class UnknownSession extends Schema.TaggedError<UnknownSession>()("HarnessRuntime.UnknownSession", {
  sessionID: Session.ID,
}) {}

export class NativeSession extends Schema.TaggedError<NativeSession>()("HarnessRuntime.NativeSession", {
  sessionID: Session.ID,
}) {}

export class UnboundSession extends Schema.TaggedError<UnboundSession>()("HarnessRuntime.UnboundSession", {
  sessionID: Session.ID,
}) {}

export class ProviderBindingConflict extends Schema.TaggedError<ProviderBindingConflict>()(
  "HarnessRuntime.ProviderBindingConflict",
  {
    sessionID: Session.ID,
    sessionProvider: Harness.Provider,
    storeProvider: Harness.Provider,
  },
) {}

export interface CreateInput {
  readonly id?: Session.ID
  readonly title?: string
  readonly provider: Harness.Provider
  readonly location: Location.Ref
}

export interface ReadInput {
  readonly sessionID: Session.ID
  readonly after?: Harness.ReplayCursor
  readonly limit?: number
}

export interface Read {
  readonly snapshot: Harness.Snapshot
  readonly log: readonly Harness.LogEntry[]
  readonly capability: Harness.CapabilitySnapshot
  /** The caller must replace its state with `snapshot` when its cursor expired. */
  readonly expired: boolean
}

export interface Detail {
  readonly snapshot: Harness.Snapshot
  readonly capability: Harness.CapabilitySnapshot
}

export interface Replay {
  readonly log: readonly Harness.LogEntry[]
  readonly expired: boolean
}

export interface Dependencies {
  readonly config: Pick<Config.Interface, "entries">
  readonly serverConfigDirectory: string
  /** Checks a configured profile only on the server that owns the launch. */
  readonly profileDirectory: HarnessProfile.DirectoryValidator
  readonly readiness: Pick<HarnessReadiness.Interface, "probe">
  readonly store: HarnessStore.Interface
  readonly session: Pick<Session.Interface, "create" | "get">
}

export interface Options {
  /** A short server-local TTL prevents client refreshes from repeatedly launching provider probes. */
  readonly readinessTTL?: Duration.Input
}

export interface Interface {
  /** Returns the effective client-safe harness configuration. */
  readonly config: () => Effect.Effect<HarnessConfig.PublicInfo>
  readonly capabilities: () => Effect.Effect<readonly Harness.CapabilitySnapshot[]>
  readonly create: (
    input: CreateInput,
  ) => Effect.Effect<
    Session.Info,
    | WorkspaceUnsupported
    | ProviderDisabled
    | ProviderUnavailable
    | Session.NotFoundError
    | Session.ExecutionKindConflictError
  >
  /** Validates only the durable Session and immutable harness binding. */
  readonly validate: (
    sessionID: Session.ID,
  ) => Effect.Effect<void, UnknownSession | NativeSession | UnboundSession | ProviderBindingConflict>
  /** Reads the current projection without decoding its replay history. */
  readonly snapshot: (
    sessionID: Session.ID,
  ) => Effect.Effect<Harness.Snapshot, UnknownSession | NativeSession | UnboundSession | ProviderBindingConflict>
  /** Reads the current projection and its server-derived capability. */
  readonly detail: (
    sessionID: Session.ID,
  ) => Effect.Effect<Detail, UnknownSession | NativeSession | UnboundSession | ProviderBindingConflict>
  /** Reads a replay page without reconstructing the current projection or probing readiness. */
  readonly replay: (
    input: ReadInput,
  ) => Effect.Effect<Replay, UnknownSession | NativeSession | UnboundSession | ProviderBindingConflict>
  readonly read: (
    input: ReadInput,
  ) => Effect.Effect<Read, UnknownSession | NativeSession | UnboundSession | ProviderBindingConflict>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessRuntime") {}

export function make(dependencies: Dependencies, options: Options = {}): Effect.Effect<Interface> {
  return Effect.gen(function* () {
    // The cache key never leaves Core. A changed effective executable receives a distinct entry;
    // the TTL bounds staleness if a command at the same path is upgraded or removed.
    const readiness = yield* Cache.make<string, Harness.Readiness>({
      capacity: readinessCacheCapacity,
      timeToLive: options.readinessTTL ?? readinessTTL,
      lookup: (key) => dependencies.readiness.probe(readinessInput(key)),
    })
    const settings = Effect.fn("HarnessRuntime.settings")(function* () {
      return HarnessConfig.resolve(yield* dependencies.config.entries(), {
        serverConfigDirectory: dependencies.serverConfigDirectory,
      })
    })
    const assess = Effect.fn("HarnessRuntime.assess")(function* (
      settings: HarnessConfig.Settings,
      provider: Harness.Provider,
    ) {
      if (!HarnessConfig.eligible(settings, provider))
        return { available: false, readiness: { state: "unavailable" } } satisfies Assessment
      const selected = HarnessConfig.snapshot(settings, provider)
      // A profile is optional. When present, however, it must be an explicit
      // server-local directory; do not resolve a name against this Session's
      // project directory or reveal it through the public capability.
      if (!selected) return { available: false, readiness: { state: "configuration-required" } } satisfies Assessment
      const profile = settings.providers[provider].profile
      if (profile !== undefined && !(yield* dependencies.profileDirectory(profile)))
        return { available: false, readiness: { state: "configuration-required" } } satisfies Assessment
      const executable = selected.executable ?? provider
      const status = yield* Cache.get(readiness, readinessKey(provider, executable))
      return { available: status.state === "ready", readiness: status } satisfies Assessment
    })

    const sessionProvider = Effect.fn("HarnessRuntime.sessionProvider")(function* (sessionID: Session.ID) {
      const session = yield* dependencies.session
        .get(sessionID)
        .pipe(Effect.mapError(() => new UnknownSession({ sessionID })))
      if (session.executionKind === "native") return yield* new NativeSession({ sessionID })
      if (session.harness === undefined) {
        if (session.executionKind === "harness") return yield* new UnboundSession({ sessionID })
        return yield* new NativeSession({ sessionID })
      }
      return session.harness.provider
    })
    const binding = Effect.fn("HarnessRuntime.binding")(function* (sessionID: Session.ID) {
      const provider = yield* sessionProvider(sessionID)
      const stored = yield* dependencies.store.binding(sessionID)
      if (!stored) return yield* new UnboundSession({ sessionID })
      if (stored.provider !== provider)
        return yield* new ProviderBindingConflict({
          sessionID,
          sessionProvider: provider,
          storeProvider: stored.provider,
        })
      return stored
    })
    const load = Effect.fn("HarnessRuntime.load")(function* (sessionID: Session.ID) {
      const provider = yield* sessionProvider(sessionID)
      const stored = yield* dependencies.store.current(sessionID)
      if (!stored) return yield* new UnboundSession({ sessionID })
      if (stored.provider !== provider)
        return yield* new ProviderBindingConflict({
          sessionID,
          sessionProvider: provider,
          storeProvider: stored.provider,
        })
      return { provider, snapshot: stored }
    })

    return {
      config: () => settings().pipe(Effect.map(HarnessConfig.publicSettings)),
      capabilities: Effect.fn("HarnessRuntime.capabilities")(function* () {
        const resolved = yield* settings()
        return yield* Effect.forEach(
          providers,
          (provider) => assess(resolved, provider).pipe(Effect.map((value) => capability(provider, "ready", value))),
          { concurrency: 2 },
        )
      }),
      create: Effect.fn("HarnessRuntime.create")(function* (input) {
        if (input.location.workspaceID !== undefined)
          return yield* new WorkspaceUnsupported({ workspaceID: input.location.workspaceID })
        const resolved = yield* settings()
        if (!HarnessConfig.eligible(resolved, input.provider))
          return yield* new ProviderDisabled({ provider: input.provider })
        if (!(yield* assess(resolved, input.provider)).available)
          return yield* new ProviderUnavailable({ provider: input.provider })
        return yield* dependencies.session.create({
          ...(input.id === undefined ? {} : { id: input.id }),
          ...(input.title === undefined ? {} : { title: input.title }),
          location: input.location,
          executionKind: "harness",
          harness: { provider: input.provider },
        })
      }),
      validate: (sessionID) => binding(sessionID).pipe(Effect.asVoid),
      snapshot: Effect.fn("HarnessRuntime.snapshot")(function* (sessionID) {
        return publicSnapshot((yield* load(sessionID)).snapshot)
      }),
      detail: Effect.fn("HarnessRuntime.detail")(function* (sessionID) {
        const stored = yield* load(sessionID)
        const resolved = yield* settings()
        const assessment = yield* assess(resolved, stored.provider)
        return {
          snapshot: publicSnapshot(stored.snapshot),
          capability: capability(
            stored.provider,
            stored.snapshot.lifecycle,
            assessment,
            stored.snapshot.freshness,
            stored.snapshot.launch?.evidence,
          ),
        } satisfies Detail
      }),
      replay: Effect.fn("HarnessRuntime.replay")(function* (input) {
        const provider = yield* sessionProvider(input.sessionID)
        const stored = yield* dependencies.store.replay(input)
        if (!stored) return yield* new UnboundSession({ sessionID: input.sessionID })
        if (stored.provider !== provider)
          return yield* new ProviderBindingConflict({
            sessionID: input.sessionID,
            sessionProvider: provider,
            storeProvider: stored.provider,
          })
        return { log: publicReplay(stored.log), expired: stored.expired } satisfies Replay
      }),
      read: Effect.fn("HarnessRuntime.read")(function* (input) {
        const provider = yield* sessionProvider(input.sessionID)
        const stored = yield* dependencies.store.read(input)
        if (!stored) return yield* new UnboundSession({ sessionID: input.sessionID })
        if (stored.snapshot.provider !== provider)
          return yield* new ProviderBindingConflict({
            sessionID: input.sessionID,
            sessionProvider: provider,
            storeProvider: stored.snapshot.provider,
          })
        const resolved = yield* settings()
        const assessment = yield* assess(resolved, stored.snapshot.provider)
        return {
          snapshot: publicSnapshot(stored.snapshot),
          log: publicReplay(stored.log),
          capability: capability(
            stored.snapshot.provider,
            stored.snapshot.lifecycle,
            assessment,
            stored.snapshot.freshness,
            stored.snapshot.launch?.evidence,
          ),
          expired: stored.expired,
        } satisfies Read
      }),
    }
  })
}

function readinessKey(provider: Harness.Provider, executable: string) {
  return `${provider}\0${executable}`
}

function readinessInput(key: string): HarnessReadiness.Input {
  if (key.startsWith("codex\0")) return { provider: "codex", executable: key.slice("codex\0".length) }
  return { provider: "claude", executable: key.slice("claude\0".length) }
}

interface Assessment {
  readonly available: boolean
  readonly readiness: Harness.Readiness
}

function capability(
  provider: Harness.Provider,
  lifecycle: Harness.Lifecycle,
  assessment: Assessment,
  freshness?: Harness.Freshness,
  launchEvidence?: Harness.LaunchEvidence,
) {
  return {
    provider,
    readiness: assessment.readiness,
    lifecycle,
    actions: actions(lifecycle, freshness, assessment.available, launchEvidence),
    ...(freshness === undefined ? {} : { freshness }),
    ...(launchEvidence === undefined ? {} : { launchEvidence }),
  } satisfies Harness.CapabilitySnapshot
}

function actions(
  lifecycle: Harness.Lifecycle,
  freshness: Harness.Freshness | undefined,
  available: boolean,
  launchEvidence?: Harness.LaunchEvidence,
) {
  if (freshness === "replay-failed") return available ? { ...none(), retry: true } : none()
  if (freshness !== undefined && freshness !== "fresh") return none()
  // Current readiness governs a future launch, not a process admitted under a
  // prior configuration generation. Server-owned interruption remains safe
  // for any active lifecycle; provider controls require admitted evidence.
  if (lifecycle === "launching" || lifecycle === "stopping") return { ...none(), interrupt: true }
  if (lifecycle === "running") return activeActions("running", launchEvidence)
  if (lifecycle === "waiting") return activeActions("waiting", launchEvidence)
  if (!available) return none()
  if (lifecycle === "ready") return { ...none(), newRun: true }
  if (lifecycle === "settled") return { ...none(), newRun: true }
  // The default controller intentionally has no provider reconciler yet.
  if (lifecycle === "recovery-required") return none()
  return none()
}

function activeActions(lifecycle: "running" | "waiting", evidence: Harness.LaunchEvidence | undefined) {
  if (lifecycle === "running" && evidence?.capabilities.includes("steer"))
    return { ...none(), submit: true, interrupt: true, steer: true }
  if (lifecycle === "waiting")
    return {
      ...none(),
      interrupt: true,
      respond: evidence?.capabilities.includes("interaction-response") ?? false,
    }
  return { ...none(), interrupt: true }
}

function none() {
  return { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false }
}

function publicSnapshot(input: HarnessStore.Snapshot): Harness.Snapshot {
  return {
    sessionID: input.sessionID,
    provider: input.provider,
    lifecycle: input.lifecycle,
    freshness: input.freshness,
    ...(input.cursor === undefined
      ? {}
      : { cursor: { sessionID: input.cursor.sessionID, watermark: input.cursor.watermark } }),
    ...(input.recoveryReason === undefined ? {} : { recoveryReason: input.recoveryReason }),
    ...(input.conversation === undefined
      ? {}
      : { conversation: { id: input.conversation.id, provider: input.conversation.provider } }),
    ...(input.launch === undefined
      ? {}
      : {
          launch: {
            id: input.launch.id,
            provider: input.launch.provider,
            status: input.launch.status,
            ...(input.launch.reason === undefined ? {} : { reason: input.launch.reason }),
            ...(input.launch.exitCode === undefined ? {} : { exitCode: input.launch.exitCode }),
            ...(input.launch.evidence === undefined ? {} : { evidence: input.launch.evidence }),
          },
        }),
    ...(input.run === undefined
      ? {}
      : {
          run: {
            id: input.run.id,
            launchID: input.run.launchID,
            text: input.run.text,
            dispatch: input.run.dispatch,
            ...(input.run.status === undefined ? {} : { status: input.run.status }),
            ...(input.run.reason === undefined ? {} : { reason: input.run.reason }),
          },
        }),
    interactions: input.interactions.map((interaction) => ({
      id: interaction.id,
      runID: interaction.runID,
      kind: interaction.kind,
      prompt: interaction.prompt,
      status: interaction.status,
      ...(interaction.outcome === undefined ? {} : { outcome: interaction.outcome }),
    })),
    work: input.work.map((work) => ({
      id: work.id,
      runID: work.runID,
      ...(work.parentID === undefined ? {} : { parentID: work.parentID }),
      title: work.title,
      status: work.status,
    })),
    transcript: input.transcript.map((entry) => ({
      runID: entry.runID,
      ordinal: entry.ordinal,
      kind: entry.kind,
      text: entry.text,
    })),
  } satisfies Harness.Snapshot
}

function publicReplay(input: readonly HarnessStore.LogEntry[]) {
  return input.map((entry) => ({
    seq: entry.seq,
    eventID: entry.eventID,
    event: entry.event,
    created: entry.created,
  })) satisfies readonly Harness.LogEntry[]
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    return Service.of(
      yield* make({
        config: yield* Config.Service,
        serverConfigDirectory: (yield* Global.Service).config,
        profileDirectory: HarnessProfile.directoryValidator((yield* Environment.Service).files),
        readiness: yield* HarnessReadiness.Service,
        store: yield* HarnessStore.Service,
        session: yield* Session.Service,
      }),
    )
  }),
)

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [Config.node, Environment.node, Global.node, HarnessReadiness.node, HarnessStore.node, Session.node],
})
