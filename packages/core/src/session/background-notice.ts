export * as SessionBackgroundNotice from "./background-notice.js"

import { Effect } from "effect"
import type { Session } from "../session.js"
import type { SessionSchema } from "./schema.js"

/**
 * Whether a finished background job's notification should wake its Session. After a deliberate stop
 * (Esc, a declined permission, inactivity) the notification waits in the inbox for the next prompt
 * instead of restarting the turn the user just stopped. A running Session still wakes so the result
 * steers into the current turn.
 */
export const wakes = Effect.fnUntraced(function* (
  sessions: Pick<Session.Interface, "get" | "active">,
  sessionID: SessionSchema.ID,
) {
  const session = yield* sessions.get(sessionID)
  return session.outcome !== "interrupted" || (yield* sessions.active).has(sessionID)
})
