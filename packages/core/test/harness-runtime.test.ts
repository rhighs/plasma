import { describe, expect } from "bun:test"
import { DateTime, Deferred, Effect, Fiber, Layer } from "effect"
import { makeFiles, makeMemoryDriver } from "@supercode/core/environment/index"
import { HarnessProfile } from "@supercode/core/harness/profile"
import { HarnessReadiness } from "@supercode/core/harness/readiness"
import { HarnessRuntime } from "@supercode/core/harness/runtime"
import { HarnessStore } from "@supercode/core/harness/store"
import { Location } from "@supercode/core/location"
import { NotFoundError } from "@supercode/core/session"
import { AbsolutePath } from "@supercode/core/schema"
import { Config } from "@supercode/schema/config"
import { Event } from "@supercode/schema/event"
import { Harness } from "@supercode/schema/harness"
import { Money } from "@supercode/schema/money"
import { Project } from "@supercode/schema/project"
import { Session } from "@supercode/schema/session"
import { WorkspaceID } from "@supercode/schema/workspace-id"
import { testEffect } from "./lib/effect"

const it = testEffect(Layer.empty)

const location = Location.Ref.make({ directory: AbsolutePath.make("/project") })
const sessionID = Session.ID.make("ses_harness_runtime")

const sessionInfo = (input: { readonly kind?: "native" | "harness"; readonly provider?: Harness.Provider }) =>
  Session.Info.make({
    id: sessionID,
    ...(input.kind === undefined ? {} : { executionKind: input.kind }),
    ...(input.provider === undefined ? {} : { harness: { provider: input.provider } }),
    projectID: Project.ID.global,
    cost: Money.USD.zero,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: DateTime.makeUnsafe(0), updated: DateTime.makeUnsafe(0) },
    location,
  })

const settings = (
  input: {
    readonly enabled?: boolean
    readonly codex?: boolean
    readonly claude?: boolean
    readonly codexExecutable?: string
    readonly claudeExecutable?: string
    readonly codexProfile?: string
    readonly claudeProfile?: string
    readonly withoutProfiles?: boolean
  } = {},
) => [
  new Config.Document({
    type: "document",
    path: AbsolutePath.make("/server/config/supercode.jsonc"),
    info: new Config.Info({
      harness: {
        enabled: input.enabled ?? true,
        providers: {
          codex: {
            enabled: input.codex,
            executable: input.codexExecutable ?? "/server/private/codex",
            ...(input.withoutProfiles ? {} : { profile: input.codexProfile ?? "/server/private/profiles/codex" }),
          },
          claude: {
            enabled: input.claude,
            executable: input.claudeExecutable ?? "/server/private/claude",
            ...(input.withoutProfiles ? {} : { profile: input.claudeProfile ?? "/server/private/profiles/claude" }),
          },
        },
      },
    }),
  }),
]

const verifiedReadiness = (value?: Harness.Readiness) =>
  ({
    probe: ({ provider }) =>
      Effect.succeed(
        value ??
          ({
            state: "ready",
            protocol: provider === "codex" ? "codex-app-server" : "claude-stream-json",
          } as const),
      ),
  }) satisfies HarnessReadiness.Interface

function fixture(
  input: {
    readonly entries?: ReturnType<typeof settings> | (() => ReturnType<typeof settings>)
    readonly session?: Session.Info
    readonly bindingProvider?: Harness.Provider | false
    readonly snapshot?: HarnessStore.Snapshot
    readonly log?: readonly HarnessStore.LogEntry[]
    readonly expired?: boolean
    readonly profileDirectory?: HarnessProfile.DirectoryValidator
    readonly readiness?: HarnessReadiness.Interface
    readonly serverConfigDirectory?: string
  } = {},
) {
  return Effect.gen(function* () {
    const created: unknown[] = []
    const reads: Array<{
      readonly sessionID: Session.ID
      readonly after?: Harness.ReplayCursor
      readonly limit?: number
    }> = []
    let entriesReads = 0
    let legacyReads = 0
    const storeReads = { binding: 0, current: 0, get: 0, log: 0, replay: 0, read: 0 }
    const profileChecks: string[] = []
    const service = yield* HarnessRuntime.make({
      config: {
        entries: () =>
          Effect.sync(() => {
            entriesReads++
            return typeof input.entries === "function" ? input.entries() : (input.entries ?? settings())
          }),
      },
      serverConfigDirectory: input.serverConfigDirectory ?? "/server/config",
      profileDirectory: (profile) =>
        Effect.gen(function* () {
          profileChecks.push(profile)
          return yield* input.profileDirectory?.(profile) ?? Effect.succeed(true)
        }),
      readiness: input.readiness ?? verifiedReadiness(),
      session: {
        create: (create) =>
          Effect.sync(() => {
            created.push(create)
            return input.session ?? sessionInfo({ kind: "harness", provider: create.harness?.provider ?? "codex" })
          }),
        get: (id) =>
          input.session === undefined
            ? Effect.fail(new NotFoundError({ sessionID: id }))
            : Effect.succeed(input.session),
      },
      store: {
        binding: (id) =>
          Effect.sync(() => {
            storeReads.binding++
            const provider =
              input.bindingProvider === false
                ? undefined
                : (input.bindingProvider ?? input.snapshot?.provider ?? input.session?.harness?.provider)
            return provider === undefined ? undefined : { sessionID: id, provider }
          }),
        active: Effect.succeed(new Set()),
        get: () =>
          Effect.sync(() => {
            storeReads.get++
            legacyReads++
            return input.snapshot
          }),
        current: () =>
          Effect.sync(() => {
            storeReads.current++
            return input.snapshot
          }),
        run: () => Effect.succeed(undefined),
        log: () =>
          Effect.sync(() => {
            storeReads.log++
            legacyReads++
            return input.log ?? []
          }),
        replay: (read) =>
          Effect.sync(() => {
            storeReads.replay++
            if (input.snapshot === undefined) return undefined
            return {
              provider: input.snapshot.provider,
              log: (input.log ?? []).filter((entry) => read.after === undefined || entry.seq > read.after.watermark),
              expired:
                input.expired ??
                (read.after !== undefined &&
                  (read.after.sessionID !== read.sessionID ||
                    read.after.watermark > (input.snapshot.cursor?.watermark ?? -1))),
            }
          }),
        read: (read) =>
          Effect.sync(() => {
            storeReads.read++
            reads.push(read)
            if (input.snapshot === undefined) return undefined
            return {
              snapshot: input.snapshot,
              log: (input.log ?? []).filter((entry) => read.after === undefined || entry.seq > read.after.watermark),
              expired:
                input.expired ??
                (read.after !== undefined &&
                  (read.after.sessionID !== read.sessionID ||
                    read.after.watermark > (input.snapshot.cursor?.watermark ?? -1))),
            }
          }),
      },
    })
    return {
      service,
      created,
      reads,
      profileChecks,
      entriesReads: () => entriesReads,
      legacyReads: () => legacyReads,
      storeReads: () => ({ ...storeReads }),
    }
  })
}

describe("HarnessRuntime", () => {
  it.effect(
    "reports an enabled provider ready only after server protocol verification without exposing launch configuration",
    () =>
      Effect.gen(function* () {
        const probes: unknown[] = []
        const runtime = yield* fixture({
          entries: settings({ claude: false }),
          readiness: {
            probe: (input) =>
              Effect.sync(() => {
                probes.push(input)
                return { state: "ready", protocol: "codex-app-server" } as const
              }),
          },
        })
        const capabilities = yield* runtime.service.capabilities()

        expect(capabilities).toEqual([
          {
            provider: "codex",
            readiness: { state: "ready", protocol: "codex-app-server" },
            lifecycle: "ready",
            actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: true },
          },
          {
            provider: "claude",
            readiness: { state: "unavailable" },
            lifecycle: "ready",
            actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
          },
        ])
        expect(probes).toEqual([{ provider: "codex", executable: "/server/private/codex" }])
        expect(JSON.stringify(capabilities)).not.toContain("/server/private")
        expect(JSON.stringify(capabilities)).not.toContain("server-only")
      }),
  )

  it.effect("never probes an executable selected by project configuration", () =>
    Effect.gen(function* () {
      const probes: HarnessReadiness.Input[] = []
      const project = new Config.Document({
        type: "document",
        path: AbsolutePath.make("/project/supercode.json"),
        info: new Config.Info({
          harness: {
            providers: { codex: { executable: "/project/bin/codex", profile: "/project/profile" } },
          },
        }),
      })
      const runtime = yield* fixture({
        entries: () => [...settings(), project],
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      yield* runtime.service.capabilities()

      expect(probes).toContainEqual({ provider: "codex", executable: "/server/private/codex" })
      expect(probes).not.toContainEqual({ provider: "codex", executable: "/project/bin/codex" })
    }),
  )

  it.effect("marks an enabled provider unusable when its server-owned readiness probe cannot run", () =>
    Effect.gen(function* () {
      const runtime = yield* fixture({
        readiness: verifiedReadiness({ state: "unusable" }),
      })

      const capabilities = yield* runtime.service.capabilities()

      expect(capabilities).toEqual([
        {
          provider: "codex",
          readiness: { state: "unusable" },
          lifecycle: "ready",
          actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
        },
        {
          provider: "claude",
          readiness: { state: "unusable" },
          lifecycle: "ready",
          actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
        },
      ])
      expect(JSON.stringify(capabilities)).not.toContain("/server/private")
      expect(JSON.stringify(capabilities)).not.toContain("server-only")
    }),
  )

  it.effect("caches server-owned readiness by the effective executable across repeated capability reads", () =>
    Effect.gen(function* () {
      let entries = settings({ claude: false, codexExecutable: "/server/private/codex-one" })
      const probes: HarnessReadiness.Input[] = []
      const runtime = yield* fixture({
        entries: () => entries,
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      yield* runtime.service.capabilities()
      yield* runtime.service.capabilities()
      entries = settings({ claude: false, codexExecutable: "/server/private/codex-two" })
      yield* runtime.service.capabilities()

      expect(probes).toEqual([
        { provider: "codex", executable: "/server/private/codex-one" },
        { provider: "codex", executable: "/server/private/codex-two" },
      ])
    }),
  )

  it.effect("assesses independent provider capabilities concurrently while preserving provider order", () =>
    Effect.gen(function* () {
      const bothStarted = yield* Deferred.make<void>()
      const release = yield* Deferred.make<void>()
      let started = 0
      const runtime = yield* fixture({
        readiness: {
          probe: ({ provider }) =>
            Effect.gen(function* () {
              started++
              if (started === 2) yield* Deferred.succeed(bothStarted, undefined)
              yield* Deferred.await(release)
              return {
                state: "ready",
                protocol: provider === "codex" ? "codex-app-server" : "claude-stream-json",
              } as const
            }),
        },
      })

      const capabilities = yield* runtime.service.capabilities().pipe(Effect.forkChild)
      const concurrent = yield* Deferred.await(bothStarted).pipe(Effect.timeoutOption("1 second"))
      yield* Deferred.succeed(release, undefined)

      expect(concurrent._tag).toBe("Some")
      expect((yield* Fiber.join(capabilities)).map((capability) => capability.provider)).toEqual(["codex", "claude"])
    }),
  )

  it.effect("rejects a workspace location before configuration or Session.create", () =>
    Effect.gen(function* () {
      const runtime = yield* fixture()
      const error = yield* runtime.service
        .create({
          provider: "codex",
          location: Location.Ref.make({
            directory: AbsolutePath.make("/remote-project"),
            workspaceID: WorkspaceID.make("wrk_harness_runtime"),
          }),
        })
        .pipe(Effect.flip)

      expect(error).toMatchObject({
        _tag: "HarnessRuntime.WorkspaceUnsupported",
        workspaceID: WorkspaceID.make("wrk_harness_runtime"),
      })
      expect(runtime.entriesReads()).toBe(0)
      expect(runtime.created).toEqual([])
    }),
  )

  it.effect("rejects a disabled provider before Session.create", () =>
    Effect.gen(function* () {
      const runtime = yield* fixture({ entries: settings({ codex: false }) })
      const error = yield* runtime.service.create({ provider: "codex", location }).pipe(Effect.flip)

      expect(error).toMatchObject({ _tag: "HarnessRuntime.ProviderDisabled", provider: "codex" })
      expect(runtime.created).toEqual([])
    }),
  )

  it.effect("rejects an enabled provider whose server-owned probe is not ready before Session.create", () =>
    Effect.gen(function* () {
      const runtime = yield* fixture({ readiness: verifiedReadiness({ state: "incompatible" }) })
      const error = yield* runtime.service.create({ provider: "codex", location }).pipe(Effect.flip)

      expect(error).toMatchObject({ _tag: "HarnessRuntime.ProviderUnavailable", provider: "codex" })
      expect(runtime.created).toEqual([])
    }),
  )

  it.effect("keeps malformed profile references configuration-required without probing or exposing the path", () =>
    Effect.gen(function* () {
      const probes: HarnessReadiness.Input[] = []
      const runtime = yield* fixture({
        entries: settings({ codexProfile: "operator-work", claude: false }),
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      const capabilities = yield* runtime.service.capabilities()
      const error = yield* runtime.service.create({ provider: "codex", location }).pipe(Effect.flip)

      expect(capabilities[0]).toEqual({
        provider: "codex",
        readiness: { state: "configuration-required" },
        lifecycle: "ready",
        actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
      })
      expect(probes).toEqual([])
      expect(error).toMatchObject({ _tag: "HarnessRuntime.ProviderUnavailable", provider: "codex" })
      expect(JSON.stringify({ capabilities, error })).not.toContain("operator-work")
      expect(runtime.created).toEqual([])
    }),
  )

  it.effect("requires configured profiles to be existing directories before readiness or admission", () =>
    Effect.gen(function* () {
      const files = makeFiles(makeMemoryDriver())
      const profileDirectory = HarnessProfile.directoryValidator(files)
      const valid = "/server/private/profiles/valid"
      yield* files.mkdir(valid)
      yield* files.write("/server/private/profiles/file", new Uint8Array([1]))

      yield* Effect.forEach(
        ["/server/private/profiles/missing", "/server/private/profiles/file"],
        (profile) =>
          Effect.gen(function* () {
            const probes: HarnessReadiness.Input[] = []
            const runtime = yield* fixture({
              entries: settings({ codexProfile: profile, claude: false }),
              profileDirectory,
              readiness: {
                probe: (input) =>
                  Effect.sync(() => {
                    probes.push(input)
                    return { state: "ready", protocol: "codex-app-server" } as const
                  }),
              },
            })

            const capabilities = yield* runtime.service.capabilities()
            const error = yield* runtime.service.create({ provider: "codex", location }).pipe(Effect.flip)

            expect(capabilities[0]?.readiness).toEqual({ state: "configuration-required" })
            expect(probes).toEqual([])
            expect(runtime.created).toEqual([])
            expect(JSON.stringify({ capabilities, error })).not.toContain(profile)
          }),
        { discard: true },
      )

      const probes: HarnessReadiness.Input[] = []
      const runtime = yield* fixture({
        entries: settings({ codexProfile: valid, claude: false }),
        profileDirectory,
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      const capabilities = yield* runtime.service.capabilities()
      yield* runtime.service.create({ provider: "codex", location })

      expect(capabilities[0]?.readiness).toEqual({ state: "ready", protocol: "codex-app-server" })
      expect(probes).toEqual([{ provider: "codex", executable: "/server/private/codex" }])
      expect(runtime.created).toHaveLength(1)
      expect(runtime.profileChecks).toEqual([valid, valid])
      expect(JSON.stringify(capabilities)).not.toContain(valid)
    }),
  )

  it.effect("keeps the provider default behavior when no profile is configured", () =>
    Effect.gen(function* () {
      const probes: HarnessReadiness.Input[] = []
      const runtime = yield* fixture({
        entries: settings({ withoutProfiles: true, claude: false }),
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      const capabilities = yield* runtime.service.capabilities()

      expect(capabilities[0]?.readiness).toEqual({ state: "ready", protocol: "codex-app-server" })
      expect(probes).toEqual([{ provider: "codex", executable: "/server/private/codex" }])
    }),
  )

  it.effect("creates through Session with the immutable harness binding", () =>
    Effect.gen(function* () {
      const runtime = yield* fixture()
      const created = yield* runtime.service.create({
        provider: "claude",
        location,
        id: sessionID,
        title: "Harness work",
      })

      expect(created).toMatchObject({ executionKind: "harness", harness: { provider: "claude" } })
      expect(runtime.created).toEqual([
        {
          id: sessionID,
          title: "Harness work",
          location,
          executionKind: "harness",
          harness: { provider: "claude" },
        },
      ])
    }),
  )

  it.effect("rejects unknown and native Sessions before reading HarnessStore", () =>
    Effect.gen(function* () {
      const unknown = yield* fixture()
      const unknownError = yield* unknown.service.read({ sessionID }).pipe(Effect.flip)
      expect(unknownError).toMatchObject({ _tag: "HarnessRuntime.UnknownSession", sessionID })
      expect(unknown.reads).toEqual([])
      expect(unknown.storeReads()).toEqual({ binding: 0, current: 0, get: 0, log: 0, replay: 0, read: 0 })

      const native = yield* fixture({ session: sessionInfo({ kind: "native" }) })
      const nativeError = yield* native.service.read({ sessionID }).pipe(Effect.flip)
      expect(nativeError).toMatchObject({ _tag: "HarnessRuntime.NativeSession", sessionID })
      expect(native.reads).toEqual([])
      expect(native.storeReads()).toEqual({ binding: 0, current: 0, get: 0, log: 0, replay: 0, read: 0 })
    }),
  )

  it.effect("validates unbound and provider-mismatched harness Sessions without projection or readiness reads", () =>
    Effect.gen(function* () {
      const unbound = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        bindingProvider: false,
      })
      expect(yield* unbound.service.validate(sessionID).pipe(Effect.flip)).toMatchObject({
        _tag: "HarnessRuntime.UnboundSession",
        sessionID,
      })
      expect(unbound.storeReads()).toEqual({ binding: 1, current: 0, get: 0, log: 0, replay: 0, read: 0 })
      expect(unbound.entriesReads()).toBe(0)

      const mismatch = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        bindingProvider: "claude",
      })
      expect(yield* mismatch.service.validate(sessionID).pipe(Effect.flip)).toMatchObject({
        _tag: "HarnessRuntime.ProviderBindingConflict",
        sessionID,
        sessionProvider: "codex",
        storeProvider: "claude",
      })
      expect(mismatch.storeReads()).toEqual({ binding: 1, current: 0, get: 0, log: 0, replay: 0, read: 0 })
      expect(mismatch.entriesReads()).toBe(0)
    }),
  )

  it.effect("reads a public snapshot and exclusive replay facts after the caller cursor", () =>
    Effect.gen(function* () {
      const runID = Harness.RunID.make("hrun_harness_runtime")
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          revision: Harness.ConfigurationRevision.make(`hcfg_${"a".repeat(32)}`),
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: ["interaction-response"],
      })
      const snapshot = {
        sessionID,
        provider: "codex" as const,
        lifecycle: "waiting" as const,
        freshness: "fresh" as const,
        cursor: Harness.ReplayCursor.make({ sessionID, watermark: 3 }),
        launch: {
          id: Harness.LaunchID.make("hlaunch_harness_runtime"),
          provider: "codex" as const,
          status: "active" as const,
          evidence,
        },
        interactions: [
          {
            id: Harness.InteractionID.make("hint_harness_runtime"),
            runID,
            kind: "approval" as const,
            prompt: "Approve the normalized request",
            status: "pending" as const,
          },
        ],
        work: [],
        transcript: [],
      } satisfies HarnessStore.Snapshot
      const log = [
        {
          sessionID,
          seq: 3,
          eventID: Event.ID.make("evt_harness_runtime_at_cursor"),
          event: {
            type: Harness.Event.Bound.type,
            data: Harness.Event.Bound.data.make({ sessionID, provider: "codex" }),
          },
          created: 3,
        },
        {
          sessionID,
          seq: 4,
          eventID: Event.ID.make("evt_harness_runtime_after_cursor"),
          event: {
            type: Harness.Event.Interaction.Requested.type,
            data: Harness.Event.Interaction.Requested.data.make({
              sessionID,
              interaction: snapshot.interactions[0],
            }),
          },
          created: 4,
        },
      ] satisfies readonly HarnessStore.LogEntry[]
      const runtime = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        snapshot,
        log,
      })

      const after = Harness.ReplayCursor.make({ sessionID, watermark: 3 })
      const result = yield* runtime.service.read({ sessionID, after })

      expect(result.snapshot).toEqual(snapshot)
      expect(result.log).toEqual([
        {
          seq: 4,
          eventID: Event.ID.make("evt_harness_runtime_after_cursor"),
          event: log[1].event,
          created: 4,
        },
      ])
      expect(result.log[0]).not.toHaveProperty("sessionID")
      expect(result.expired).toBe(false)
      expect(runtime.reads).toEqual([{ sessionID, after }])
      expect(runtime.legacyReads()).toBe(0)
      expect(result.capability).toEqual({
        provider: "codex",
        readiness: { state: "ready", protocol: "codex-app-server" },
        lifecycle: "waiting",
        freshness: "fresh",
        actions: { submit: false, interrupt: true, respond: true, recover: false, retry: false, newRun: false },
        launchEvidence: evidence,
      })

      const expired = yield* runtime.service.read({
        sessionID,
        after: Harness.ReplayCursor.make({ sessionID, watermark: 4 }),
      })
      expect(expired).toMatchObject({ snapshot, log: [], expired: true })

      const unavailable = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        snapshot,
        log,
        readiness: verifiedReadiness({ state: "missing" }),
      })
      const unavailableDetail = yield* unavailable.service.read({ sessionID })
      expect(unavailableDetail.capability).toEqual({
        provider: "codex",
        readiness: { state: "missing" },
        lifecycle: "waiting",
        freshness: "fresh",
        actions: { submit: false, interrupt: true, respond: true, recover: false, retry: false, newRun: false },
        launchEvidence: evidence,
      })
    }),
  )

  it.effect("keeps active steer controls bound to admitted evidence after current readiness changes", () =>
    Effect.gen(function* () {
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          revision: Harness.ConfigurationRevision.make(`hcfg_${"b".repeat(32)}`),
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: ["steer"],
      })
      const snapshot = {
        sessionID,
        provider: "codex" as const,
        lifecycle: "running" as const,
        freshness: "fresh" as const,
        launch: {
          id: Harness.LaunchID.make("hlaunch_harness_runtime_steer"),
          provider: "codex" as const,
          status: "active" as const,
          evidence,
        },
        interactions: [],
        work: [],
        transcript: [],
      } satisfies HarnessStore.Snapshot
      const runtime = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        snapshot,
        readiness: verifiedReadiness({ state: "missing" }),
      })

      expect((yield* runtime.service.detail(sessionID)).capability).toEqual({
        provider: "codex",
        readiness: { state: "missing" },
        lifecycle: "running",
        freshness: "fresh",
        actions: {
          submit: true,
          interrupt: true,
          respond: false,
          steer: true,
          recover: false,
          retry: false,
          newRun: false,
        },
        launchEvidence: evidence,
      })
    }),
  )

  it.effect("keeps a launch-qualified capability snapshot redacted", () =>
    Effect.gen(function* () {
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
      })
      const snapshot = {
        sessionID,
        provider: "codex" as const,
        lifecycle: "settled" as const,
        freshness: "fresh" as const,
        launch: {
          id: Harness.LaunchID.make("hlaunch_harness_runtime_evidence"),
          provider: "codex" as const,
          status: "ended" as const,
          evidence,
        },
        interactions: [],
        work: [],
        transcript: [],
      } satisfies HarnessStore.Snapshot
      const runtime = yield* fixture({ session: sessionInfo({ provider: "codex" }), snapshot })

      const detail = yield* runtime.service.detail(sessionID)

      expect(detail.snapshot.launch?.evidence).toEqual(evidence)
      expect(detail.capability.launchEvidence).toEqual(evidence)
      expect(JSON.stringify(detail)).not.toContain("/server/private")
      expect(JSON.stringify(detail)).not.toContain("CODEX_HOME")
    }),
  )

  it.effect("uses narrow durable reads for current details, replay pages, and mutation validation", () =>
    Effect.gen(function* () {
      const snapshot = {
        sessionID,
        provider: "codex" as const,
        lifecycle: "ready" as const,
        freshness: "fresh" as const,
        cursor: Harness.ReplayCursor.make({ sessionID, watermark: 1 }),
        interactions: [],
        work: [],
        transcript: [],
      } satisfies HarnessStore.Snapshot
      const log = [
        {
          sessionID,
          seq: 1,
          eventID: Event.ID.make("evt_harness_runtime_narrow"),
          event: {
            type: Harness.Event.Bound.type,
            data: Harness.Event.Bound.data.make({ sessionID, provider: "codex" }),
          },
          created: 1,
        },
      ] satisfies readonly HarnessStore.LogEntry[]
      const probes: HarnessReadiness.Input[] = []
      const runtime = yield* fixture({
        session: sessionInfo({ provider: "codex" }),
        snapshot,
        log,
        readiness: {
          probe: (input) =>
            Effect.sync(() => {
              probes.push(input)
              return { state: "ready", protocol: "codex-app-server" } as const
            }),
        },
      })

      expect((yield* runtime.service.detail(sessionID)).snapshot).toEqual(snapshot)
      expect(yield* runtime.service.snapshot(sessionID)).toEqual(snapshot)
      expect(
        yield* runtime.service.replay({
          sessionID,
          after: Harness.ReplayCursor.make({ sessionID, watermark: 0 }),
        }),
      ).toEqual({
        log: [{ seq: 1, eventID: log[0].eventID, event: log[0].event, created: 1 }],
        expired: false,
      })
      yield* runtime.service.validate(sessionID)

      expect(runtime.storeReads()).toEqual({ binding: 1, current: 2, get: 0, log: 0, replay: 1, read: 0 })
      expect(runtime.entriesReads()).toBe(1)
      expect(probes).toEqual([{ provider: "codex", executable: "/server/private/codex" }])
    }),
  )

  it.effect("does not advertise recovery before the server has a provider reconciler", () =>
    Effect.gen(function* () {
      const snapshot = {
        sessionID,
        provider: "codex" as const,
        lifecycle: "recovery-required" as const,
        freshness: "fresh" as const,
        recoveryReason: "The prior launch must be reconciled.",
        interactions: [],
        work: [],
        transcript: [],
      } satisfies HarnessStore.Snapshot
      const runtime = yield* fixture({ session: sessionInfo({ provider: "codex" }), snapshot })

      const result = yield* runtime.service.read({ sessionID })

      expect(result.capability).toEqual({
        provider: "codex",
        readiness: { state: "ready", protocol: "codex-app-server" },
        lifecycle: "recovery-required",
        freshness: "fresh",
        actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
      })
    }),
  )
})
