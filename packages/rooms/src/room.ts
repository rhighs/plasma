import type { Agent } from "@supercode/schema/agent"

/**
 * The `ruleRef` marker core stores verbatim on a room channel. Core never interprets it;
 * the plugin uses it to recognize the rooms it manages, including legacy rooms adopted by
 * the migration that rewrote `rule = 'room'` rows.
 */
export const ROOMS_REF = "supercode.rooms"

/** The most members a single post can wake; bounds one round's fan-out. */
export const ROUND_MAX = 12

export interface RoomMember {
  readonly name: string
  readonly agent: string
  readonly focus?: string
}

const MEMBER_HANDLE = /^[a-z0-9][a-z0-9_-]{0,31}$/

export const memberHandle = (raw: string) =>
  raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32)
    .replace(/-+$/g, "")

export const normalize = (name: string) => name.trim().replace(/^#/, "").toLowerCase()

export const roomSlug = (title: string) =>
  normalize(title)
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/[-._]+$/g, "")

/** Keep only members that can hold a room seat: a usable handle and a chat-capable subagent type. */
export const validRoster = (
  proposed: ReadonlyArray<{ name: string; agent?: string; focus?: string }>,
  available: ReadonlyArray<Agent.Info>,
) => {
  const byID = new Map<string, Agent.Info>(available.map((agent) => [agent.id, agent]))
  const seen = new Set<string>()
  const refused: string[] = []
  const members = proposed.flatMap((item): RoomMember[] => {
    const name = memberHandle(item.name)
    if (!MEMBER_HANDLE.test(name)) {
      refused.push(`"${item.name}" is not a usable member name.`)
      return []
    }
    if (seen.has(name)) {
      refused.push(`"${name}" is listed twice.`)
      return []
    }
    const agent = item.agent ? byID.get(item.agent) : byID.get("general")
    if (!agent) {
      refused.push(`"${item.agent ?? "general"}" cannot join a room: not an available chat-capable subagent.`)
      return []
    }
    seen.add(name)
    return [{ name, agent: agent.id, ...(item.focus?.trim() ? { focus: item.focus.trim() } : {}) }]
  })
  return { members, refused }
}

export const roomIntro = (input: { room: string; title: string; description: string; member: RoomMember }) =>
  [
    `You are "${input.member.name}" in the room #${input.room} — "${input.title}": ${input.description}.`,
    ...(input.member.focus ? [`Your focus: ${input.member.focus}.`] : []),
    "",
    "This room is a group chat between the user and the agents on this problem. Write like a person in a group chat: one or two short sentences per message, no headings, no bullet lists, no acknowledgements.",
    `Read the room first with channel({ action: "read", name: "#${input.room}" }). Then introduce yourself in one short line — who you are and what you will focus on — with message({ action: "send", to: "#${input.room}", text: "..." }). Then stop and wait for the user.`,
  ].join("\n")
