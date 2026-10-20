import { describe, expect, test } from "bun:test"
import { DateTime, Schema } from "effect"
import { Harness } from "../src/index.js"
import { EventManifest } from "../src/event-manifest.js"
import { Money } from "../src/money.js"
import { Project } from "../src/project.js"
import { AbsolutePath } from "../src/schema.js"
import { Session } from "../src/session.js"
import { SessionID } from "../src/session-id.js"

describe("Harness", () => {
  test("defines a redacted server-owned capability contract", () => {
    expect(Schema.decodeUnknownSync(Harness.ExecutionKind)("harness")).toBe("harness")
    expect(() => Schema.decodeUnknownSync(Harness.ExecutionKind)("external")).toThrow()

    const capability = Schema.decodeUnknownSync(Harness.CapabilitySnapshot)({
      provider: "codex",
      readiness: { state: "authentication-required" },
      lifecycle: "ready",
      actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
    })

    expect(Schema.encodeSync(Harness.CapabilitySnapshot)(capability)).toEqual({
      provider: "codex",
      readiness: { state: "authentication-required" },
      lifecycle: "ready",
      actions: { submit: false, interrupt: false, respond: false, recover: false, retry: false, newRun: false },
    })
    expect(Harness.CapabilitySnapshot.fields).not.toHaveProperty("credentials")
    expect(Harness.CapabilitySnapshot.fields).not.toHaveProperty("environment")
    expect(Harness.Event.Interaction.Settled.data.fields).not.toHaveProperty("response")
    expect(Harness.Event.Interaction.Settled.data.fields).not.toHaveProperty("answer")
    expect(
      Schema.decodeUnknownSync(Harness.ReplayFact)({
        type: Harness.Event.Interaction.Settled.type,
        data: {
          sessionID: "ses_harness",
          interactionID: "hint_harness",
          outcome: "accepted",
          responseFingerprint: "a".repeat(64),
        },
      }),
    ).toEqual({
      type: Harness.Event.Interaction.Settled.type,
      data: {
        sessionID: SessionID.make("ses_harness"),
        interactionID: Harness.InteractionID.make("hint_harness"),
        outcome: "accepted",
      },
    })
  })

  test("publishes redacted version-qualified protocol-readiness evidence", () => {
    const evidence = Harness.ReadinessEvidence.make({
      version: "1.2.3",
      authentication: "not-preflighted",
      capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
    })
    expect(
      Schema.decodeUnknownSync(Harness.Readiness)({ state: "ready", protocol: "codex-app-server", evidence }),
    ).toEqual({
      state: "ready",
      protocol: "codex-app-server",
      evidence,
    })
    expect(Schema.decodeUnknownSync(Harness.Readiness)({ state: "missing" })).toEqual({ state: "missing" })
    expect(Schema.decodeUnknownSync(Harness.Readiness)({ state: "unusable" })).toEqual({ state: "unusable" })
    expect(Schema.decodeUnknownSync(Harness.Readiness)({ state: "incompatible" })).toEqual({ state: "incompatible" })
    expect(() => Schema.decodeUnknownSync(Harness.Readiness)({ state: "ready", protocol: "codex-v999" })).toThrow()
    expect(() =>
      Schema.decodeUnknownSync(Harness.Readiness)({
        state: "ready",
        protocol: "codex-app-server",
        evidence: { ...evidence, version: "development" },
      }),
    ).toThrow()
  })

  test("publishes durable harness events through the shared manifests", () => {
    const sessionID = SessionID.make("ses_harness")
    const event = Harness.Event.Run.Admitted.data.make({
      sessionID,
      runID: Harness.RunID.make("hrun_test"),
      launchID: Harness.LaunchID.make("hlaunch_test"),
      text: "Implement the server contract",
    })

    expect(event).toEqual({
      sessionID,
      runID: Harness.RunID.make("hrun_test"),
      launchID: Harness.LaunchID.make("hlaunch_test"),
      text: "Implement the server contract",
    })
    expect(Harness.Event.Run.Admitted.durable).toEqual({ aggregate: "sessionID", version: 1 })
    expect(EventManifest.Server.get("harness.run.admitted")).toBe(Harness.Event.Run.Admitted)
    expect(EventManifest.Durable.get("harness.run.admitted.1")).toBe(Harness.Event.Run.Admitted)

    const launch = Harness.Event.Launch.Admitted.data.make({
      sessionID,
      launchID: Harness.LaunchID.make("hlaunch_test"),
      provider: "codex",
      evidence: {
        configuration: {
          revision: Harness.ConfigurationRevision.make(`hcfg_${"a".repeat(32)}`),
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: ["conversation-resume", "interaction-response", "steer", "worker-observation"],
      },
    })
    expect(JSON.stringify(launch)).not.toContain("/server/")
    expect(JSON.stringify(launch)).not.toContain("CODEX_HOME")

    const legacyLaunch = Schema.decodeUnknownSync(Harness.Event.Launch.Admitted.data)({
      sessionID,
      launchID: "hlaunch_legacy",
      provider: "codex",
      evidence: {
        configuration: {
          executable: "configured",
          profile: "configured",
          environment: "minimal-allowlist",
        },
        protocol: "codex-app-server",
        version: "1.2.3",
        authentication: "not-preflighted",
        capabilities: [],
      },
    })
    expect(legacyLaunch.evidence?.configuration.revision).toBeUndefined()
  })

  test("publishes a safe ephemeral interaction-resolution notification", () => {
    const resolved = Harness.Event.Interaction.Resolved.data.make({
      sessionID: SessionID.make("ses_harness"),
      interactionID: Harness.InteractionID.make("hint_harness"),
      outcome: "accepted",
    })

    expect(resolved).toEqual({
      sessionID: SessionID.make("ses_harness"),
      interactionID: Harness.InteractionID.make("hint_harness"),
      outcome: "accepted",
    })
    expect(Harness.Event.Interaction.Resolved.data.fields).not.toHaveProperty("responseFingerprint")
    expect(Harness.Event.Interaction.Resolved.data.fields).not.toHaveProperty("answer")
    expect(Harness.Event.Definitions).toContain(Harness.Event.Interaction.Resolved)
    expect(Harness.Event.DurableDefinitions).not.toContain(Harness.Event.Interaction.Resolved)
    expect(EventManifest.Server.get(Harness.Event.Interaction.Resolved.type)).toBe(Harness.Event.Interaction.Resolved)
    expect(EventManifest.Durable.has(`${Harness.Event.Interaction.Resolved.type}.1`)).toBe(false)
  })

  test("keeps pre-fingerprint interaction settlements decodable while new settlements use v2", () => {
    const v1 = {
      id: "evt_harness_settled_v1",
      type: Harness.Event.Interaction.Settled.type,
      created: 12,
      durable: { aggregateID: "ses_harness", seq: 0, version: 1 },
      data: { sessionID: "ses_harness", interactionID: "hint_harness", outcome: "accepted" },
    }
    const legacyResponse = {
      ...v1,
      data: { sessionID: "ses_harness", interactionID: "hint_harness", response: "private answer" },
    }

    expect(
      Schema.encodeUnknownSync(Harness.DurableLog)(Schema.decodeUnknownSync(Harness.DurableLog)(v1)),
    ).toMatchObject({
      durable: { version: 1 },
      data: v1.data,
    })
    const decodedLegacyResponse = Schema.decodeUnknownSync(Harness.DurableLog)(legacyResponse)
    expect(decodedLegacyResponse).toMatchObject({
      durable: { version: 1 },
      data: { sessionID: "ses_harness", interactionID: "hint_harness" },
    })
    expect(JSON.stringify(decodedLegacyResponse)).not.toContain("private answer")
    expect(Harness.Event.Interaction.Settled.durable.version).toBe(2)
    expect(EventManifest.Durable.get("harness.interaction.settled.1")).toBe(Harness.Event.Interaction.SettledV1)
    expect(EventManifest.Durable.get("harness.interaction.settled.2")).toBe(Harness.Event.Interaction.Settled)
    expect(Harness.Event.Definitions).not.toContain(Harness.Event.Interaction.Settled)
    expect(EventManifest.ServerDefinitions).not.toContain(Harness.Event.Interaction.Settled)
    expect(EventManifest.Server.has("harness.interaction.settled")).toBe(false)
    expect(EventManifest.Latest.has("harness.interaction.settled")).toBe(false)
  })

  test("uses durable cursors and explicit sync freshness", () => {
    expect(Schema.decodeUnknownSync(Harness.Freshness)("stale-reconciling")).toBe("stale-reconciling")
    expect(Schema.decodeUnknownSync(Harness.ReplayCursor)({ sessionID: "ses_harness", watermark: 4 })).toEqual({
      sessionID: SessionID.make("ses_harness"),
      watermark: 4,
    })
  })

  test("keeps a session's execution kind and provider binding explicit", () => {
    const session = Schema.decodeUnknownSync(Session.Info)({
      id: "ses_harness",
      projectID: Project.ID.global,
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      time: { created: 0, updated: 0 },
      location: { directory: AbsolutePath.make("/project") },
      executionKind: "harness",
      harness: { provider: "codex" },
    })

    expect(session).toMatchObject({ executionKind: "harness", harness: { provider: "codex" } })
    expect(Schema.encodeSync(Session.Info)(session)).toMatchObject({
      executionKind: "harness",
      harness: { provider: "codex" },
    })
    expect(Money.USD.make(session.cost)).toBe(Money.USD.zero)
    expect(session.time.created).toEqual(DateTime.makeUnsafe(0))
  })
})
