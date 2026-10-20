import { describe, expect } from "bun:test"
import { Deferred, Effect, Fiber } from "effect"
import { HarnessContainedProcess } from "@supercode/core/harness/contained-process"
import { HarnessConfig } from "@supercode/core/harness/config"
import { HarnessController } from "@supercode/core/harness/controller"
import { HarnessProcess } from "@supercode/core/harness/process"
import { HarnessStore } from "@supercode/core/harness/store"
import { Harness } from "@supercode/schema/harness"
import type { Event } from "@supercode/schema/event"
import { SessionID } from "@supercode/schema/session-id"
import { hostEnvironmentLayer } from "./fixture/environment"
import { testEffect } from "./lib/effect"

const it = testEffect(hostEnvironmentLayer)

const sessionID = SessionID.make("ses_harness_controller")
const encoder = new TextEncoder()
const decoder = new TextDecoder()

const fixture = (
  input: {
    readonly existing?: HarnessStore.Run
    readonly existingSessionID?: SessionID
    readonly failWriteAt?: number
    readonly failSettledPublication?: () => boolean
    readonly command?: HarnessController.CommandResolver
    readonly provider?: Harness.Provider
    readonly registerBridge?: boolean
    readonly pauseCancellation?: {
      readonly started: Deferred.Deferred<void>
      readonly release: Deferred.Deferred<void>
    }
    readonly pauseStop?: {
      readonly started: Deferred.Deferred<void>
      readonly release: Deferred.Deferred<void>
    }
    readonly projectSettled?: boolean
    readonly snapshot?: HarnessStore.Snapshot
  } = {},
) =>
  Effect.gen(function* () {
    const exits = new Map<Harness.LaunchID, Deferred.Deferred<HarnessProcess.Exit, HarnessProcess.Failure>>()
    const events: Array<{ readonly type: string; readonly data: unknown }> = []
    const runs = new Map<Harness.RunID, HarnessStore.StoredRun>(
      input.existing === undefined
        ? []
        : [[input.existing.id, { sessionID: input.existingSessionID ?? sessionID, run: input.existing }]],
    )
    const starts: HarnessProcess.Input[] = []
    const stops: Harness.LaunchID[] = []
    const writes: string[] = []
    const commands: HarnessController.LaunchInput[] = []
    const settled = yield* Deferred.make<void>()
    let bridge: HarnessContainedProcess.Bridge | undefined
    let bound = true
    const provider = input.provider ?? "claude"
    let snapshot: HarnessStore.Snapshot = input.snapshot ?? {
      sessionID,
      provider,
      lifecycle: "ready",
      freshness: "fresh",
      interactions: [],
      work: [],
      transcript: [],
    }

    const controller = yield* HarnessController.make({
      store: {
        binding: (id) => Effect.succeed(bound ? { sessionID: id, provider } : undefined),
        get: () => Effect.succeed(snapshot),
        run: (runID) => Effect.succeed(runs.get(runID)),
      },
      events: {
        publish: (definition, data) =>
          (definition.type === Harness.Event.Interaction.Cancelled.type && input.pauseCancellation
            ? Deferred.succeed(input.pauseCancellation.started, undefined).pipe(
                Effect.andThen(Deferred.await(input.pauseCancellation.release)),
              )
            : Effect.void
          ).pipe(
            Effect.andThen(
              definition.type === Harness.Event.Interaction.Settled.type && input.failSettledPublication?.()
                ? Effect.die(new Error("Controlled durable interaction settlement failed."))
                : Effect.void,
            ),
            Effect.andThen(
              Effect.sync(() => {
                events.push({ type: definition.type, data })
                if (definition.type === Harness.Event.Run.Admitted.type) {
                  const run = data as Event.Data<typeof Harness.Event.Run.Admitted>
                  runs.set(run.runID, {
                    sessionID: run.sessionID,
                    run: {
                      id: run.runID,
                      launchID: run.launchID,
                      text: run.text,
                      dispatch: "admitted",
                    },
                  })
                  return
                }
                if (definition.type === Harness.Event.Interaction.Requested.type) {
                  const requested = data as Event.Data<typeof Harness.Event.Interaction.Requested>
                  snapshot = {
                    ...snapshot,
                    lifecycle: "waiting",
                    interactions: [...snapshot.interactions, { ...requested.interaction, status: "pending" }],
                  }
                  return
                }
                if (definition.type === Harness.Event.Interaction.Settled.type) {
                  if (input.projectSettled === false) return
                  const response = data as Event.Data<typeof Harness.Event.Interaction.Settled>
                  snapshot = {
                    ...snapshot,
                    lifecycle: "running",
                    interactions: snapshot.interactions.map((interaction) =>
                      interaction.id === response.interactionID
                        ? {
                            ...interaction,
                            status: "settled",
                            outcome: response.outcome,
                            responseFingerprint: response.responseFingerprint,
                          }
                        : interaction,
                    ),
                  }
                  return
                }
                if (definition.type === Harness.Event.Interaction.Cancelled.type) {
                  const cancellation = data as Event.Data<typeof Harness.Event.Interaction.Cancelled>
                  snapshot = {
                    ...snapshot,
                    lifecycle: "running",
                    interactions: snapshot.interactions.map((interaction) =>
                      interaction.id === cancellation.interactionID
                        ? { ...interaction, status: "cancelled" }
                        : interaction,
                    ),
                  }
                }
              }),
            ),
            Effect.andThen(
              definition.type === Harness.Event.Launch.Ended.type ||
                definition.type === Harness.Event.Launch.RecoveryRequired.type
                ? Deferred.succeed(settled, undefined).pipe(Effect.asVoid)
                : Effect.void,
            ),
          ),
      },
      command: (command) =>
        input.command
          ? input.command(command)
          : Effect.sync(() => {
              commands.push(command)
              return { executable: "controlled", args: [], cwd: "/project" }
            }),
      process: (process) => {
        bridge = process.bridge
        return Effect.succeed({
          spawn: (launch) =>
            Effect.gen(function* () {
              starts.push(launch)
              const exit = yield* Deferred.make<HarnessProcess.Exit, HarnessProcess.Failure>()
              exits.set(launch.launchID, exit)
              if (input.registerBridge !== false) {
                yield* process.bridge.started?.(launch, {
                  write: (bytes) =>
                    Effect.sync(() => {
                      writes.push(decoder.decode(bytes))
                    }).pipe(
                      Effect.andThen(() =>
                        input.failWriteAt === writes.length
                          ? Effect.fail(new Error("Controlled provider write failed."))
                          : Effect.void,
                      ),
                    ),
                }) ?? Effect.void
              }
              return {
                wait: Deferred.await(exit),
                stop: Effect.sync(() => {
                  stops.push(launch.launchID)
                }).pipe(
                  Effect.andThen(
                    input.pauseStop
                      ? Deferred.succeed(input.pauseStop.started, undefined).pipe(
                          Effect.andThen(Deferred.await(input.pauseStop.release)),
                        )
                      : Effect.void,
                  ),
                  Effect.andThen(Deferred.succeed(exit, { code: null })),
                  Effect.asVoid,
                ),
              }
            }),
        })
      },
    })

    const output = (launchID: Harness.LaunchID, value: string) => {
      const launch = starts.find((entry) => entry.launchID === launchID)
      if (!launch || !bridge?.output) return Effect.die(new Error(`Launch is not bridged: ${launchID}`))
      return bridge.output(launch, { stream: "stdout", bytes: encoder.encode(value) })
    }

    const exit = (launchID: Harness.LaunchID, code: number | null) => {
      const deferred = exits.get(launchID)
      if (!deferred) return Effect.die(new Error(`Launch was never spawned: ${launchID}`))
      return Deferred.succeed(deferred, { code })
    }

    const fail = (launchID: Harness.LaunchID, error: HarnessProcess.Failure) => {
      const deferred = exits.get(launchID)
      if (!deferred) return Effect.die(new Error(`Launch was never spawned: ${launchID}`))
      return Deferred.fail(deferred, error)
    }

    return {
      commands,
      controller,
      events,
      exit,
      fail,
      output,
      settled,
      snapshot: () => snapshot,
      starts,
      stops,
      unbind: () => {
        bound = false
      },
      writes,
    }
  })

describe("HarnessController", () => {
  it.effect("snapshots provider-specific profile environments before a child is admitted", () =>
    Effect.gen(function* () {
      const settings: HarnessConfig.Settings = {
        enabled: true,
        providers: {
          codex: { enabled: true, executable: "/server/bin/codex", profile: "/profiles/codex-one" },
          claude: { enabled: true, executable: "/server/bin/claude", profile: "/profiles/claude-two" },
        },
      }
      const profileDirectory = () => Effect.succeed(true)
      const codex = yield* HarnessController.launchCommand(
        { provider: "codex" },
        settings,
        "/project",
        profileDirectory,
      )
      const claude = yield* HarnessController.launchCommand(
        { provider: "claude" },
        settings,
        "/project",
        profileDirectory,
      )

      expect(codex).toEqual({
        executable: "/server/bin/codex",
        args: ["app-server"],
        cwd: "/project",
        environment: { CODEX_HOME: "/profiles/codex-one" },
      })
      expect(claude).toMatchObject({
        executable: "/server/bin/claude",
        environment: { CLAUDE_CONFIG_DIR: "/profiles/claude-two" },
      })
      expect(codex?.environment).not.toHaveProperty("CLAUDE_CONFIG_DIR")
      expect(claude?.environment).not.toHaveProperty("CODEX_HOME")
      expect(Object.isFrozen(codex)).toBe(true)
      expect(Object.isFrozen(codex?.environment)).toBe(true)

      const reloaded: HarnessConfig.Settings = {
        ...settings,
        providers: {
          ...settings.providers,
          codex: { ...settings.providers.codex, profile: "/profiles/codex-reloaded" },
        },
      }
      expect(
        (yield* HarnessController.launchCommand({ provider: "codex" }, reloaded, "/project", profileDirectory))
          ?.environment,
      ).toEqual({
        CODEX_HOME: "/profiles/codex-reloaded",
      })
      expect(codex?.environment).toEqual({ CODEX_HOME: "/profiles/codex-one" })
    }),
  )

  it.effect("captures only redacted version-qualified evidence with a launch command", () =>
    Effect.gen(function* () {
      const executable = "/server/private/bin/codex"
      const profile = "/server/private/profiles/codex"
      const settings: HarnessConfig.Settings = {
        enabled: true,
        providers: {
          codex: { enabled: true, executable, profile },
          claude: { enabled: false },
        },
      }
      const readiness = Harness.Readiness.make({
        state: "ready",
        protocol: "codex-app-server",
        evidence: {
          version: "1.2.3",
          authentication: "not-preflighted",
          capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
        },
      })
      const plan = yield* HarnessController.launchPlan(
        { provider: "codex" },
        settings,
        "/project",
        () => Effect.succeed(true),
        { probe: () => Effect.succeed(readiness) },
      )

      expect(plan).toMatchObject({
        command: { executable, environment: { CODEX_HOME: profile } },
        evidence: {
          configuration: {
            revision: expect.stringMatching(/^hcfg_[a-f0-9]{32}$/),
            executable: "configured",
            profile: "configured",
            environment: "minimal-allowlist",
          },
          protocol: "codex-app-server",
          version: "1.2.3",
          authentication: "not-preflighted",
        },
      })
      expect(JSON.stringify(plan?.evidence)).not.toContain(executable)
      expect(JSON.stringify(plan?.evidence)).not.toContain(profile)
      expect(JSON.stringify(plan?.evidence)).not.toContain("CODEX_HOME")
    }),
  )

  it.effect("persists launch evidence in admission while keeping private command data local", () =>
    Effect.gen(function* () {
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "claude-stream-json",
        version: "2.3.4",
        authentication: "not-preflighted",
        capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
      })
      const harness = yield* fixture({
        command: () =>
          Effect.succeed({
            command: { executable: "/server/private/claude", args: [], cwd: "/project", environment: { SECRET: "no" } },
            evidence,
          }),
      })

      yield* harness.controller.run({
        sessionID,
        id: Harness.RunID.make("hrun_harness_controller_launch_evidence"),
        text: "Start controlled work",
      })

      expect(harness.events[0]).toEqual({
        type: Harness.Event.Launch.Admitted.type,
        data: expect.objectContaining({ sessionID, provider: "claude", evidence }),
      })
      expect(JSON.stringify(harness.events[0])).not.toContain("/server/private")
      expect(JSON.stringify(harness.events[0])).not.toContain("SECRET")
    }),
  )

  it.effect("refuses an invalid profile without admitting a child or echoing its path", () =>
    Effect.gen(function* () {
      const profile = "named-operator-profile"
      const settings: HarnessConfig.Settings = {
        enabled: true,
        providers: {
          codex: { enabled: true, profile },
          claude: { enabled: false },
        },
      }
      const harness = yield* fixture({
        provider: "codex",
        command: (input) =>
          HarnessController.launchCommand(input, settings, "/project", () => Effect.succeed(true)).pipe(
            Effect.flatMap((command) =>
              command === undefined
                ? Effect.fail(new HarnessController.CommandUnavailable(input))
                : Effect.succeed(command),
            ),
          ),
      })

      const error = yield* harness.controller
        .run({ sessionID, id: Harness.RunID.make("hrun_harness_controller_invalid_profile"), text: "Never start" })
        .pipe(Effect.flip)

      expect(error).toMatchObject({ _tag: "HarnessController.CommandUnavailable", sessionID, provider: "codex" })
      expect(JSON.stringify(error)).not.toContain(profile)
      expect(harness.starts).toEqual([])
      expect(harness.events).toEqual([])
    }),
  )

  it.effect("refuses a profile that is no longer a directory before child admission", () =>
    Effect.gen(function* () {
      const profile = "/server/private/profiles/file"
      const settings: HarnessConfig.Settings = {
        enabled: true,
        providers: {
          codex: { enabled: true, profile },
          claude: { enabled: false },
        },
      }
      const harness = yield* fixture({
        provider: "codex",
        command: (input) =>
          HarnessController.launchCommand(input, settings, "/project", () => Effect.succeed(false)).pipe(
            Effect.flatMap((command) =>
              command === undefined
                ? Effect.fail(new HarnessController.CommandUnavailable(input))
                : Effect.succeed(command),
            ),
          ),
      })

      const error = yield* harness.controller
        .run({ sessionID, id: Harness.RunID.make("hrun_harness_controller_file_profile"), text: "Never start" })
        .pipe(Effect.flip)

      expect(error).toMatchObject({ _tag: "HarnessController.CommandUnavailable", sessionID, provider: "codex" })
      expect(JSON.stringify(error)).not.toContain(profile)
      expect(harness.starts).toEqual([])
      expect(harness.events).toEqual([])
    }),
  )

  it.effect("reuses a durably admitted matching run after a controller restart", () =>
    Effect.gen(function* () {
      const existing: HarnessStore.Run = {
        id: Harness.RunID.make("hrun_harness_controller_retry"),
        launchID: Harness.LaunchID.make("hlaunch_harness_controller_retry"),
        text: "Resume the durable admission",
        dispatch: "acknowledged",
        status: "succeeded",
      }
      const harness = yield* fixture({ existing })

      expect(
        yield* harness.controller.run({ sessionID, id: existing.id, text: "Resume the durable admission" }),
      ).toEqual(existing)
      expect(harness.starts).toEqual([])
      expect(harness.events).toEqual([])
      expect(
        yield* harness.controller.run({ sessionID, id: existing.id, text: "A competing payload" }).pipe(
          Effect.map(() => undefined),
          Effect.catch((error) => Effect.succeed(error)),
        ),
      ).toMatchObject({ _tag: "HarnessController.RunConflict", sessionID, runID: existing.id })
    }),
  )

  it.effect("rejects a caller-supplied run id already admitted by another Session", () =>
    Effect.gen(function* () {
      const existing: HarnessStore.Run = {
        id: Harness.RunID.make("hrun_harness_controller_foreign"),
        launchID: Harness.LaunchID.make("hlaunch_harness_controller_foreign"),
        text: "A durable run owned elsewhere",
        dispatch: "acknowledged",
        status: "succeeded",
      }
      const harness = yield* fixture({
        existing,
        existingSessionID: SessionID.make("ses_harness_controller_foreign"),
      })

      expect(
        yield* harness.controller.run({ sessionID, id: existing.id, text: existing.text }).pipe(Effect.flip),
      ).toMatchObject({ _tag: "HarnessController.RunConflict", sessionID, runID: existing.id })
      expect(harness.starts).toEqual([])
      expect(harness.events).toEqual([])
    }),
  )

  it.effect("reuses an active matching admission after a lost response", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()
      const runID = Harness.RunID.make("hrun_harness_controller_active_retry")
      const first = yield* harness.controller.run({ sessionID, id: runID, text: "Do not deliver this twice" })

      expect(yield* harness.controller.run({ sessionID, id: runID, text: "Do not deliver this twice" })).toMatchObject({
        id: runID,
        launchID: first.launchID,
        text: first.text,
      })
      expect(harness.starts).toHaveLength(1)
      expect(harness.events.filter((event) => event.type === Harness.Event.Run.Admitted.type)).toHaveLength(1)
      expect(harness.writes).toHaveLength(1)
    }),
  )

  it.effect("resumes a safely settled Codex conversation through the owned bridge", () =>
    Effect.gen(function* () {
      const priorLaunchID = Harness.LaunchID.make("hlaunch_harness_controller_prior")
      const priorRunID = Harness.RunID.make("hrun_harness_controller_prior")
      const conversation = {
        id: Harness.ConversationID.make("hconv_codex_thr_saved"),
        provider: "codex" as const,
      }
      const harness = yield* fixture({
        provider: "codex",
        snapshot: {
          sessionID,
          provider: "codex",
          lifecycle: "settled",
          freshness: "fresh",
          conversation,
          launch: { id: priorLaunchID, provider: "codex", status: "ended", exitCode: 0 },
          run: {
            id: priorRunID,
            launchID: priorLaunchID,
            text: "Finished safely",
            dispatch: "acknowledged",
            status: "succeeded",
          },
          interactions: [],
          work: [],
          transcript: [],
        },
      })
      const runID = Harness.RunID.make("hrun_harness_controller_resume")
      yield* harness.controller.run({ sessionID, id: runID, text: "Continue the safe conversation" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      expect(harness.commands).toEqual([expect.objectContaining({ provider: "codex", conversation })])
      expect(JSON.parse(harness.writes[0] ?? "{}")).toMatchObject({ method: "initialize" })

      yield* harness.output(launch.launchID, '{"id":1,"result":{}}\n')
      expect(JSON.parse(harness.writes[2] ?? "{}")).toMatchObject({
        method: "thread/resume",
        params: { threadId: "thr_saved", cwd: "/project" },
      })

      yield* harness.output(launch.launchID, '{"id":2,"result":{"thread":{"id":"thr_saved"}}}\n')
      expect(JSON.parse(harness.writes[3] ?? "{}")).toMatchObject({
        method: "turn/start",
        params: { threadId: "thr_saved" },
      })
      yield* harness.output(launch.launchID, '{"id":3,"result":{"turn":{"id":"turn_resumed"}}}\n')
      yield* harness.exit(launch.launchID, 0)
      yield* Deferred.await(harness.settled)

      expect(harness.events.filter((event) => event.type === Harness.Event.Conversation.Identified.type)).toEqual([])
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Launch.RecoveryRequired.type)
    }),
  )

  it.effect("does not reopen a recovery-required conversation", () =>
    Effect.gen(function* () {
      const priorLaunchID = Harness.LaunchID.make("hlaunch_harness_controller_uncertain")
      const harness = yield* fixture({
        provider: "codex",
        snapshot: {
          sessionID,
          provider: "codex",
          lifecycle: "recovery-required",
          freshness: "fresh",
          conversation: { id: Harness.ConversationID.make("hconv_codex_thr_uncertain"), provider: "codex" },
          launch: { id: priorLaunchID, provider: "codex", status: "recovery-required" },
          run: {
            id: Harness.RunID.make("hrun_harness_controller_uncertain"),
            launchID: priorLaunchID,
            text: "Do not replay this",
            dispatch: "indeterminate",
          },
          interactions: [],
          work: [],
          transcript: [],
        },
      })

      const error = yield* harness.controller
        .run({
          sessionID,
          id: Harness.RunID.make("hrun_harness_controller_after_uncertain"),
          text: "This must not resume or replay",
        })
        .pipe(Effect.flip)

      expect(error).toMatchObject({ _tag: "HarnessController.RecoveryUnavailable", sessionID })
      expect(harness.commands).toEqual([])
      expect(harness.starts).toEqual([])
      expect(harness.writes).toEqual([])
    }),
  )

  it.effect("marks a resumed Codex thread uncertain when the provider returns another thread", () =>
    Effect.gen(function* () {
      const priorLaunchID = Harness.LaunchID.make("hlaunch_harness_controller_codex_mismatch_prior")
      const priorRunID = Harness.RunID.make("hrun_harness_controller_codex_mismatch_prior")
      const harness = yield* fixture({
        provider: "codex",
        snapshot: {
          sessionID,
          provider: "codex",
          lifecycle: "settled",
          freshness: "fresh",
          conversation: { id: Harness.ConversationID.make("hconv_codex_thr_saved"), provider: "codex" },
          launch: { id: priorLaunchID, provider: "codex", status: "ended", exitCode: 0 },
          run: {
            id: priorRunID,
            launchID: priorLaunchID,
            text: "Finished safely",
            dispatch: "acknowledged",
            status: "succeeded",
          },
          interactions: [],
          work: [],
          transcript: [],
        },
      })
      yield* harness.controller.run({
        sessionID,
        id: Harness.RunID.make("hrun_harness_controller_codex_mismatch"),
        text: "Continue only the saved thread",
      })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(launch.launchID, '{"id":1,"result":{}}\n')
      yield* harness.output(launch.launchID, '{"id":2,"result":{"thread":{"id":"thr_other"}}}\n')
      yield* Deferred.await(harness.settled)
      yield* harness.exit(launch.launchID, 0)

      expect(harness.writes.map((value) => JSON.parse(value).method)).not.toContain("turn/start")
      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Launch.RecoveryRequired.type)
      expect(JSON.stringify(harness.events)).not.toContain("thr_other")
    }),
  )

  it.effect("builds private Claude resume arguments only from an opaque safe conversation", () =>
    Effect.sync(() => {
      expect(
        HarnessController.claudeArgs({
          id: Harness.ConversationID.make("hconv_claude_sess_saved"),
          provider: "claude",
        }),
      ).toEqual(expect.arrayContaining(["--resume", "sess_saved"]))
      expect(HarnessController.claudeArgs()).toContain("--print")
      expect(HarnessController.claudeArgs()).not.toContain("--resume")
    }),
  )

  it.effect("marks a resumed Claude session uncertain instead of accepting a different provider session", () =>
    Effect.gen(function* () {
      const priorLaunchID = Harness.LaunchID.make("hlaunch_harness_controller_claude_mismatch_prior")
      const priorRunID = Harness.RunID.make("hrun_harness_controller_claude_mismatch_prior")
      const harness = yield* fixture({
        snapshot: {
          sessionID,
          provider: "claude",
          lifecycle: "settled",
          freshness: "fresh",
          conversation: { id: Harness.ConversationID.make("hconv_claude_sess_saved"), provider: "claude" },
          launch: { id: priorLaunchID, provider: "claude", status: "ended", exitCode: 0 },
          run: {
            id: priorRunID,
            launchID: priorLaunchID,
            text: "Finished safely",
            dispatch: "acknowledged",
            status: "succeeded",
          },
          interactions: [],
          work: [],
          transcript: [],
        },
      })
      yield* harness.controller.run({
        sessionID,
        id: Harness.RunID.make("hrun_harness_controller_claude_mismatch"),
        text: "Continue only the saved session",
      })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(launch.launchID, '{"type":"system","subtype":"init","session_id":"sess_other"}\n')
      yield* Deferred.await(harness.settled)
      yield* harness.exit(launch.launchID, 0)

      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Launch.RecoveryRequired.type)
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Conversation.Identified.type)
      expect(JSON.stringify(harness.events)).not.toContain("sess_other")
    }),
  )

  it.effect("acknowledges a delivered Claude run before clean process completion", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()
      const runID = Harness.RunID.make("hrun_harness_controller_acknowledged")
      const run = yield* harness.controller.run({ sessionID, id: runID, text: "Build the server-owned bridge" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      expect(run).toEqual({
        id: runID,
        launchID: launch.launchID,
        text: "Build the server-owned bridge",
        dispatch: "intended",
      })
      expect(JSON.parse(harness.writes[0] ?? "{}")).toMatchObject({
        type: "user",
        message: { content: [{ type: "text", text: "Build the server-owned bridge" }] },
      })
      expect(
        yield* harness.controller.steer({
          sessionID,
          id: Harness.RunID.make("hrun_harness_controller_stale"),
          text: "This stale run must not receive a steer",
        }),
      ).toBeFalse()
      expect(harness.writes).toHaveLength(1)

      yield* harness.output(
        launch.launchID,
        '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Accepted"}}}\n',
      )
      yield* harness.exit(launch.launchID, 0)
      yield* Deferred.await(harness.settled)

      expect(harness.events.map((event) => event.type)).toEqual([
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Run.DispatchIntended.type,
        Harness.Event.Run.DispatchAcknowledged.type,
        Harness.Event.Transcript.Appended.type,
        Harness.Event.Run.Terminalized.type,
        Harness.Event.Launch.Ended.type,
      ])
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Launch.RecoveryRequired.type)
    }),
  )

  it.effect("stops a resident provider after its terminal fact and admits the next run", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()
      const firstRunID = Harness.RunID.make("hrun_harness_controller_terminal_first")
      yield* harness.controller.run({ sessionID, id: firstRunID, text: "Finish this provider turn" })
      const first = harness.starts[0]
      if (!first) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(first.launchID, '{"type":"result","subtype":"success"}\n')
      yield* Deferred.await(harness.settled)

      expect(harness.stops).toEqual([first.launchID])
      expect(harness.events.filter((event) => event.type === Harness.Event.Run.Terminalized.type)).toHaveLength(1)
      expect(harness.events.filter((event) => event.type === Harness.Event.Launch.Ended.type)).toHaveLength(1)

      const secondRunID = Harness.RunID.make("hrun_harness_controller_terminal_second")
      yield* harness.controller.run({ sessionID, id: secondRunID, text: "Start the next provider turn" })
      expect(harness.starts).toHaveLength(2)
    }),
  )

  it.effect("closes provider input before an interrupt waits for the owned child", () =>
    Effect.gen(function* () {
      const stopStarted = yield* Deferred.make<void>()
      const releaseStop = yield* Deferred.make<void>()
      const harness = yield* fixture({ pauseStop: { started: stopStarted, release: releaseStop } })
      const runID = Harness.RunID.make("hrun_harness_controller_interrupt_closes_input")
      yield* harness.controller.run({ sessionID, id: runID, text: "Do not accept a late steer" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      const interrupt = yield* harness.controller
        .interrupt(sessionID)
        .pipe(Effect.forkChild({ startImmediately: true }))
      yield* Deferred.await(stopStarted)

      expect(yield* harness.controller.steer({ sessionID, id: runID, text: "This must not reach the provider" })).toBe(
        false,
      )
      expect(harness.writes).toHaveLength(1)
      yield* Deferred.succeed(releaseStop, undefined)
      expect(yield* Fiber.join(interrupt)).toBeTrue()
      yield* Deferred.await(harness.settled)
      expect(harness.stops).toEqual([launch.launchID])
    }),
  )

  it.effect("marks a launch recoverable instead of falling back when no live bridge is registered", () =>
    Effect.gen(function* () {
      const harness = yield* fixture({ registerBridge: false })
      const runID = Harness.RunID.make("hrun_harness_controller_missing_bridge")
      const result = yield* harness.controller
        .run({ sessionID, id: runID, text: "Never deliver without a live bridge" })
        .pipe(
          Effect.map(() => undefined),
          Effect.catch((error) => Effect.succeed(error)),
        )
      yield* Deferred.await(harness.settled)

      expect(result).toMatchObject({ _tag: "HarnessController.LiveBridgeUnavailable", sessionID })
      expect(harness.events.map((event) => event.type)).toEqual([
        Harness.Event.Launch.Admitted.type,
        Harness.Event.Run.Admitted.type,
        Harness.Event.Run.DispatchIndeterminate.type,
        Harness.Event.Launch.RecoveryRequired.type,
      ])
      expect(harness.writes).toEqual([])
    }),
  )

  it.effect(
    "holds run admission until its idle removal finalizer completes and rejects recovery-required launches",
    () =>
      Effect.gen(function* () {
        const active = yield* fixture()
        const runID = Harness.RunID.make("hrun_harness_controller_remove")
        yield* active.controller.run({ sessionID, id: runID, text: "Stop before removal" })
        const launch = active.starts[0]
        if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))
        const finalizing = yield* Deferred.make<void>()
        const releaseFinalizer = yield* Deferred.make<void>()
        const removal = yield* active.controller
          .remove({
            sessionID,
            finalize: () =>
              Deferred.succeed(finalizing, undefined).pipe(
                Effect.andThen(Deferred.await(releaseFinalizer)),
                Effect.andThen(Effect.sync(active.unbind)),
              ),
          })
          .pipe(Effect.forkChild({ startImmediately: true }))
        yield* Deferred.await(finalizing)

        expect(active.stops).toEqual([launch.launchID])
        expect(active.events.map((event) => event.type)).toContain(Harness.Event.Run.Terminalized.type)
        expect(active.events.map((event) => event.type)).toContain(Harness.Event.Launch.Ended.type)
        const competing = yield* active.controller
          .run({
            sessionID,
            id: Harness.RunID.make("hrun_harness_controller_remove_competing"),
            text: "Must not launch",
          })
          .pipe(Effect.flip, Effect.forkChild({ startImmediately: true }))
        expect(competing.pollUnsafe()).toBeUndefined()
        expect(active.starts).toHaveLength(1)
        yield* Deferred.succeed(releaseFinalizer, undefined)
        yield* Fiber.join(removal)
        expect(yield* Fiber.join(competing)).toMatchObject({ _tag: "HarnessController.UnboundSession", sessionID })
        expect(active.starts).toHaveLength(1)

        const recovery = yield* fixture({
          snapshot: {
            sessionID,
            provider: "claude",
            lifecycle: "recovery-required",
            freshness: "fresh",
            launch: {
              id: Harness.LaunchID.make("hlaunch_harness_controller_remove_recovery"),
              provider: "claude",
              status: "recovery-required",
            },
            interactions: [],
            work: [],
            transcript: [],
          },
        })
        expect(
          yield* recovery.controller.remove({ sessionID, finalize: () => Effect.void }).pipe(Effect.flip),
        ).toMatchObject({
          _tag: "HarnessController.RecoveryUnavailable",
          sessionID,
        })
        expect(recovery.stops).toEqual([])
      }),
  )

  it.effect("settles before forwarding and admits only an exact retry after forwarding becomes uncertain", () =>
    Effect.gen(function* () {
      const harness = yield* fixture({ failWriteAt: 2 })
      const runID = Harness.RunID.make("hrun_harness_controller_response_failure")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_response_failure_response_1",
      )
      yield* harness.controller.run({ sessionID, id: runID, text: "Ask the operator before proceeding" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )
      const result = yield* harness.controller
        .respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
        .pipe(
          Effect.map(() => undefined),
          Effect.catch((error) => Effect.succeed(error)),
        )
      yield* Deferred.await(harness.settled)

      expect(result).toMatchObject({
        _tag: "HarnessController.DispatchIndeterminate",
        sessionID,
        runID,
      })
      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Interaction.Requested.type)
      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Interaction.Settled.type)
      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Launch.RecoveryRequired.type)
      expect(JSON.stringify(harness.events)).not.toContain("private answer")
      expect(harness.writes).toHaveLength(2)
      expect(
        yield* harness.controller.respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" }),
      ).toMatchObject({ id: interactionID, status: "settled", outcome: "accepted" })
      expect(harness.writes).toHaveLength(2)
      expect(
        yield* harness.controller
          .respond({ sessionID, interactionID, outcome: "accepted", answer: "competing private answer" })
          .pipe(Effect.flip),
      ).toMatchObject({ _tag: "HarnessController.InteractionConflict", sessionID, interactionID })
      expect(harness.writes).toHaveLength(2)
    }),
  )

  it.effect("rejects a retry of a pre-fingerprint settlement", () =>
    Effect.gen(function* () {
      const interactionID = Harness.InteractionID.make("hint_harness_controller_pre_fingerprint")
      const harness = yield* fixture({
        snapshot: {
          sessionID,
          provider: "claude",
          lifecycle: "running",
          freshness: "fresh",
          interactions: [
            {
              id: interactionID,
              runID: Harness.RunID.make("hrun_harness_controller_pre_fingerprint"),
              kind: "approval",
              prompt: "Approve this operation?",
              status: "settled",
              outcome: "accepted",
            },
          ],
          work: [],
          transcript: [],
        },
      })

      expect(
        yield* harness.controller
          .respond({ sessionID, interactionID, outcome: "accepted", answer: "same private answer" })
          .pipe(Effect.flip),
      ).toMatchObject({ _tag: "HarnessController.InteractionConflict", sessionID, interactionID })
      expect(harness.events).toEqual([])
      expect(harness.writes).toEqual([])
    }),
  )

  it.effect("forwards a response only after durable settlement and removes correlations after", () =>
    Effect.gen(function* () {
      let failSettlement = true
      const first = yield* fixture({ failSettledPublication: () => failSettlement })
      const runID = Harness.RunID.make("hrun_harness_controller_settlement_correlation")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_settlement_correlation_response_1",
      )
      yield* first.controller.run({ sessionID, id: runID, text: "Ask before continuing" })
      const launch = first.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))
      yield* first.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )

      const failed = yield* first.controller
        .respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
        .pipe(Effect.exit)
      expect(failed._tag).toBe("Failure")
      expect(first.writes).toHaveLength(1)

      failSettlement = false
      expect(
        yield* first.controller.respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" }),
      ).toMatchObject({ id: interactionID, status: "settled", outcome: "accepted" })
      expect(first.writes).toHaveLength(2)
      const settledAt = first.events.findIndex((event) => event.type === Harness.Event.Interaction.Settled.type)
      const resolvedAt = first.events.findIndex((event) => event.type === Harness.Event.Interaction.Resolved.type)
      expect(resolvedAt).toBeGreaterThan(settledAt)
      expect(first.events[resolvedAt]).toEqual({
        type: Harness.Event.Interaction.Resolved.type,
        data: { sessionID, interactionID, outcome: "accepted" },
      })
      expect(JSON.stringify(first.events[resolvedAt])).not.toContain("responseFingerprint")
      expect(JSON.stringify(first.events[resolvedAt])).not.toContain("private answer")

      const second = yield* fixture({ projectSettled: false })
      yield* second.controller.run({ sessionID, id: runID, text: "Ask before continuing" })
      const secondLaunch = second.starts[0]
      if (!secondLaunch) return yield* Effect.die(new Error("Expected a controlled provider launch"))
      yield* second.output(
        secondLaunch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )
      yield* second.controller.respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
      const retry = yield* second.controller
        .respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
        .pipe(Effect.flip)

      expect(retry).toMatchObject({ _tag: "HarnessController.LiveBridgeUnavailable", sessionID })
      expect(second.writes).toHaveLength(2)
    }),
  )

  it.effect("does not send provider controls absent from admitted evidence", () =>
    Effect.gen(function* () {
      const evidence = Harness.LaunchEvidence.make({
        configuration: {
          revision: Harness.ConfigurationRevision.make(`hcfg_${"c".repeat(32)}`),
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "claude-stream-json",
        version: "2.3.4",
        authentication: "not-preflighted",
        capabilities: [],
      })
      const harness = yield* fixture({
        command: () =>
          Effect.succeed({
            command: { executable: "controlled", args: [], cwd: "/project" },
            evidence,
          }),
      })
      const runID = Harness.RunID.make("hrun_harness_controller_unqualified_controls")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_unqualified_controls_response_1",
      )
      yield* harness.controller.run({ sessionID, id: runID, text: "Ask before continuing" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))
      yield* harness.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )

      expect(yield* harness.controller.steer({ sessionID, text: "Continue" })).toBe(false)
      expect(
        yield* harness.controller
          .respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
          .pipe(Effect.flip),
      ).toMatchObject({ _tag: "HarnessController.LiveBridgeUnavailable", sessionID })
      expect(harness.writes).toHaveLength(1)
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Interaction.Settled.type)
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Interaction.Resolved.type)
    }),
  )

  it.effect("does not send a response after a provider cancellation wins the session lock", () =>
    Effect.gen(function* () {
      const cancellationStarted = yield* Deferred.make<void>()
      const releaseCancellation = yield* Deferred.make<void>()
      const harness = yield* fixture({
        pauseCancellation: { started: cancellationStarted, release: releaseCancellation },
      })
      const runID = Harness.RunID.make("hrun_harness_controller_cancelled_response")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_cancelled_response_response_1",
      )
      yield* harness.controller.run({ sessionID, id: runID, text: "Ask the operator before proceeding" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )
      const cancellation = yield* harness
        .output(launch.launchID, '{"type":"control_cancel_request","request_id":"response_1"}\n')
        .pipe(Effect.forkChild({ startImmediately: true }))
      yield* Deferred.await(cancellationStarted)
      const response = yield* harness.controller
        .respond({ sessionID, interactionID, outcome: "accepted", answer: "private answer" })
        .pipe(
          Effect.map(() => undefined),
          Effect.catch((error) => Effect.succeed(error)),
          Effect.forkChild({ startImmediately: true }),
        )

      expect(response.pollUnsafe()).toBeUndefined()
      yield* Deferred.succeed(releaseCancellation, undefined)
      yield* Fiber.join(cancellation)
      expect(yield* Fiber.join(response)).toMatchObject({
        _tag: "HarnessController.InteractionConflict",
        sessionID,
        interactionID,
      })
      expect(harness.writes).toHaveLength(1)
      expect(harness.events.map((event) => event.type)).toContain(Harness.Event.Interaction.Cancelled.type)
      expect(harness.events.map((event) => event.type)).not.toContain(Harness.Event.Interaction.Settled.type)
      expect(JSON.stringify(harness.events)).not.toContain("private answer")
    }),
  )

  it.effect("cancels only the exiting launch's pending interaction before terminal settlement", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()
      const runID = Harness.RunID.make("hrun_harness_controller_exit_cancels_interaction")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_exit_cancels_interaction_response_1",
      )
      yield* harness.controller.run({ sessionID, id: runID, text: "Ask the operator before ending" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )
      yield* harness.exit(launch.launchID, 0)
      yield* Deferred.await(harness.settled)

      const types = harness.events.map((event) => event.type)
      expect(types.indexOf(Harness.Event.Interaction.Cancelled.type)).toBeGreaterThan(
        types.indexOf(Harness.Event.Interaction.Requested.type),
      )
      expect(types.indexOf(Harness.Event.Interaction.Cancelled.type)).toBeLessThan(
        types.indexOf(Harness.Event.Run.Terminalized.type),
      )
      expect(types.indexOf(Harness.Event.Interaction.Cancelled.type)).toBeLessThan(
        types.indexOf(Harness.Event.Launch.Ended.type),
      )
      expect(harness.snapshot().interactions).toEqual([
        expect.objectContaining({ id: interactionID, runID, status: "cancelled" }),
      ])
      expect(harness.writes).toHaveLength(1)
    }),
  )

  it.effect("cancels a pending interaction before recovery-required after observation loss", () =>
    Effect.gen(function* () {
      const harness = yield* fixture()
      const runID = Harness.RunID.make("hrun_harness_controller_recovery_cancels_interaction")
      const interactionID = Harness.InteractionID.make(
        "hint_claude_hrun_harness_controller_recovery_cancels_interaction_response_1",
      )
      yield* harness.controller.run({ sessionID, id: runID, text: "Ask the operator before observation fails" })
      const launch = harness.starts[0]
      if (!launch) return yield* Effect.die(new Error("Expected a controlled provider launch"))

      yield* harness.output(
        launch.launchID,
        '{"type":"control_request","request_id":"response_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{}}}\n',
      )
      yield* harness.fail(
        launch.launchID,
        new HarnessProcess.Failure({ operation: "wait", message: "Lost owned-process observation." }),
      )
      yield* Deferred.await(harness.settled)

      const types = harness.events.map((event) => event.type)
      expect(types.indexOf(Harness.Event.Interaction.Cancelled.type)).toBeLessThan(
        types.indexOf(Harness.Event.Launch.RecoveryRequired.type),
      )
      expect(harness.snapshot().interactions).toEqual([
        expect.objectContaining({ id: interactionID, runID, status: "cancelled" }),
      ])
      expect(types).not.toContain(Harness.Event.Run.Terminalized.type)
      expect(harness.writes).toHaveLength(1)
    }),
  )
})
