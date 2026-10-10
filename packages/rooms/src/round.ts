import type { Channel } from "@supercode/schema/channel"
import type { Session } from "@supercode/schema/session"

export interface RoundMember {
  readonly sessionID: Session.ID
  readonly notify: Channel.Notify
}

export interface RoundPost {
  readonly seq: number
  readonly from: string
}

/**
 * Who a post wakes in a room: the user's post wakes every member, and an agent's post wakes
 * the members that have not spoken since the user last did, so each voice gets one turn a
 * round and two agents cannot loop. The sender is never woken, `notify: "none"` members are
 * skipped, and the fan-out is capped.
 */
export function roundTargets(input: {
  readonly members: ReadonlyArray<RoundMember>
  readonly history: ReadonlyArray<RoundPost>
  readonly from: string
  readonly max: number
}): ReadonlyArray<Session.ID> {
  const lastUser = input.history.reduce((max, post) => (post.from === "user" ? Math.max(max, post.seq) : max), 0)
  const spoken = new Set(input.history.filter((post) => post.seq > lastUser).map((post) => post.from))
  return input.members
    .filter((member) => member.notify !== "none")
    .filter((member) => member.sessionID !== input.from)
    .filter((member) => input.from === "user" || !spoken.has(member.sessionID))
    .slice(0, input.max)
    .map((member) => member.sessionID)
}
