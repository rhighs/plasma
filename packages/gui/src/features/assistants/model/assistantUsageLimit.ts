import { CONTINUE_PROMPT } from "../../sessions/model/inFlight"
import type { Session } from "../../sessions/model/session"
import { resumeUsageLimitedSession } from "../../sessions/model/usageLimit"
import { enqueueAssistantMessage } from "./assistantMessaging"

/** Retry the existing outbox in order, or continue the stopped work once. */
export function resumeAssistantUsageLimit(session: Session): Session {
  if (!session.usageLimit || session.busy) return session
  const resumed = resumeUsageLimitedSession(session)
  return resumed.queuedMessages?.length
    ? resumed
    : enqueueAssistantMessage(resumed, {
        id: crypto.randomUUID(),
        text: CONTINUE_PROMPT,
        attachments: [],
      })
}
