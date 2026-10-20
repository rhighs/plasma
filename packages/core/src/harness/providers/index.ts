export * as HarnessProviders from "./index.js"

import { Harness } from "@supercode/schema/harness"
import type { Event } from "@supercode/schema/event"
import { conversationID } from "./claude/stream.js"
import type { Fact as ClaudeFact } from "./claude/stream.js"
import type { Fact as CodexFact } from "./codex/normalizer.js"
import type { SessionID } from "@supercode/schema/session-id"

/**
 * The common durable event envelope consumed by the launch bridge. Provider
 * correlations stay inside each adapter and never cross this boundary.
 */
export type Fact =
  | Envelope<typeof Harness.Event.Conversation.Identified>
  | Envelope<typeof Harness.Event.Run.DispatchAcknowledged>
  | Envelope<typeof Harness.Event.Run.Terminalized>
  | Envelope<typeof Harness.Event.Transcript.Appended>
  | Envelope<typeof Harness.Event.Interaction.Requested>
  | Envelope<typeof Harness.Event.Interaction.Cancelled>
  | Envelope<typeof Harness.Event.Work.Observed>
  | Envelope<typeof Harness.Event.Work.Settled>

export function codexFacts(facts: readonly CodexFact[]): readonly Fact[] {
  return facts
}

export function claudeFacts(
  input: { readonly sessionID: SessionID; readonly runID: Harness.RunID },
  facts: readonly ClaudeFact[],
): readonly Fact[] {
  return facts.map<Fact>((fact) => {
    if (fact.type === "conversation.identified") {
      return {
        event: Harness.Event.Conversation.Identified,
        data: {
          sessionID: input.sessionID,
          conversation: { id: conversationID(fact.providerSessionID), provider: "claude" },
        },
      }
    }
    if (fact.type === "transcript") {
      return {
        event: Harness.Event.Transcript.Appended,
        data: { sessionID: input.sessionID, transcript: fact.transcript },
      }
    }
    if (fact.type === "interaction.requested") {
      return {
        event: Harness.Event.Interaction.Requested,
        data: { sessionID: input.sessionID, interaction: fact.interaction },
      }
    }
    if (fact.type === "interaction.cancelled") {
      return {
        event: Harness.Event.Interaction.Cancelled,
        data: { sessionID: input.sessionID, interactionID: fact.interactionID },
      }
    }
    if (fact.type === "work.observed") {
      return {
        event: Harness.Event.Work.Observed,
        data: { sessionID: input.sessionID, work: fact.work },
      }
    }
    if (fact.type === "work.settled") {
      return {
        event: Harness.Event.Work.Settled,
        data: { sessionID: input.sessionID, workID: fact.workID, status: fact.status },
      }
    }
    return {
      event: Harness.Event.Run.Terminalized,
      data: { sessionID: input.sessionID, runID: input.runID, status: fact.status },
    }
  })
}

type Envelope<T extends Event.Definition> = {
  readonly event: T
  readonly data: Event.Data<T>
}
