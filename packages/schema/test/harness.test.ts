import { describe, expect, test } from "bun:test"
import { Schema } from "effect"
import { Harness } from "../src/index.js"
import { EventManifest } from "../src/event-manifest.js"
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
  })

  test("uses durable cursors and explicit sync freshness", () => {
    expect(Schema.decodeUnknownSync(Harness.Freshness)("stale-reconciling")).toBe("stale-reconciling")
    expect(Schema.decodeUnknownSync(Harness.ReplayCursor)({ sessionID: "ses_harness", watermark: 4 })).toEqual({
      sessionID: SessionID.make("ses_harness"),
      watermark: 4,
    })
  })
})
