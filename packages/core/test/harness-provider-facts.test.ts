import { describe, expect, test } from "bun:test"
import { HarnessProviders } from "@supercode/core/harness/providers"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { NonNegativeInt } from "@supercode/schema/schema"

describe("HarnessProviders", () => {
  test("maps Claude facts into redacted durable Harness events", () => {
    const sessionID = SessionID.make("ses_provider_facts")
    const runID = Harness.RunID.make("hrun_provider_facts")
    const interactionID = Harness.InteractionID.make("hint_provider_facts")
    const workID = Harness.WorkID.make("hwork_provider_facts")

    const facts = HarnessProviders.claudeFacts({ sessionID, runID }, [
      { type: "conversation.identified", providerSessionID: "sess_provider_facts" },
      {
        type: "transcript",
        transcript: { runID, ordinal: NonNegativeInt.make(0), kind: "output", text: "Working" },
      },
      {
        type: "interaction.requested",
        requestID: "provider-private-request",
        interaction: { id: interactionID, runID, kind: "permission", prompt: "Claude requests permission." },
      },
      {
        type: "interaction.cancelled",
        requestID: "provider-private-request",
        interactionID,
      },
      {
        type: "work.observed",
        providerWorkID: "provider-private-work",
        work: { id: workID, runID, title: "Claude task", status: "running" },
      },
      {
        type: "work.settled",
        providerWorkID: "provider-private-work",
        workID,
        status: "settled",
      },
      { type: "run.terminalized", status: "succeeded" },
    ])

    expect(facts.map((fact) => fact.event.type)).toEqual([
      Harness.Event.Conversation.Identified.type,
      Harness.Event.Transcript.Appended.type,
      Harness.Event.Interaction.Requested.type,
      Harness.Event.Interaction.Cancelled.type,
      Harness.Event.Work.Observed.type,
      Harness.Event.Work.Settled.type,
      Harness.Event.Run.Terminalized.type,
    ])
    expect(facts).toEqual([
      {
        event: Harness.Event.Conversation.Identified,
        data: {
          sessionID,
          conversation: { id: Harness.ConversationID.make("hconv_claude_sess_provider_facts"), provider: "claude" },
        },
      },
      {
        event: Harness.Event.Transcript.Appended,
        data: { sessionID, transcript: { runID, ordinal: NonNegativeInt.make(0), kind: "output", text: "Working" } },
      },
      {
        event: Harness.Event.Interaction.Requested,
        data: {
          sessionID,
          interaction: { id: interactionID, runID, kind: "permission", prompt: "Claude requests permission." },
        },
      },
      { event: Harness.Event.Interaction.Cancelled, data: { sessionID, interactionID } },
      {
        event: Harness.Event.Work.Observed,
        data: { sessionID, work: { id: workID, runID, title: "Claude task", status: "running" } },
      },
      { event: Harness.Event.Work.Settled, data: { sessionID, workID, status: "settled" } },
      { event: Harness.Event.Run.Terminalized, data: { sessionID, runID, status: "succeeded" } },
    ])
    expect(JSON.stringify(facts)).not.toContain("provider-private")
    expect(JSON.stringify(facts)).not.toContain("providerSessionID")
  })
})
