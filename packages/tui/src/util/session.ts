import type { ModelInfo, SessionInboxInfo, SessionMessageAssistant, SessionMessageInfo } from "@supercode/client"
import { Locale } from "./locale"

/**
 * Whether an interrupt should resume: a queued prompt survives the stop, and the first
 * one becomes the successor turn. Steered input and control items are not queued prompts,
 * so on their own they keep the full stop.
 */
export function hasQueuedPrompt(pending: readonly SessionInboxInfo[]) {
  return pending.some((item) => item.type === "user" && item.delivery === "queue")
}

type SessionNode = {
  id: string
  parentID?: string | null
}

export function sessionFamily<T extends SessionNode>(sessions: readonly T[], sessionID: string) {
  const byID = new Map(sessions.map((session) => [session.id, session]))
  const current = byID.get(sessionID)
  if (!current) return []

  const children = new Map<string, T[]>()
  sessions.forEach((session) => {
    if (!session.parentID) return
    const group = children.get(session.parentID)
    if (group) group.push(session)
    else children.set(session.parentID, [session])
  })

  function root(session: T): T {
    const parent = session.parentID ? byID.get(session.parentID) : undefined
    return parent ? root(parent) : session
  }

  function walk(parentID: string, ancestors: boolean[]): Array<{ session: T; prefix: string }> {
    const group = children.get(parentID) ?? []
    return group.flatMap((session, index) => {
      const last = index === group.length - 1
      const prefix =
        ancestors.length === 0
          ? ""
          : ancestors
              .slice(1)
              .map((ancestor) => (ancestor ? "   " : "│  "))
              .join("") + (last ? "└─ " : "├─ ")
      return [{ session, prefix }, ...walk(session.id, [...ancestors, last])]
    })
  }

  return walk(root(current).id, [])
}

export function lastAssistantWithUsage(messages: ReadonlyArray<SessionMessageInfo>, boundary?: string) {
  return usageMessages(messages, boundary)?.findLast(
    (message): message is SessionMessageAssistant & { tokens: NonNullable<SessionMessageAssistant["tokens"]> } =>
      message.type === "assistant" && message.tokens !== undefined,
  )
}

/**
 * Assistant messages that belong to the active context: after the last completed compaction and
 * before a staged revert boundary. Returns undefined when the boundary is not in the loaded window.
 */
function usageMessages(messages: ReadonlyArray<SessionMessageInfo>, boundary?: string) {
  const boundaryIndex = boundary ? messages.findIndex((message) => message.id === boundary) : -1
  if (boundary && boundaryIndex === -1) return undefined
  const end = boundaryIndex === -1 ? messages.length : boundaryIndex
  const compactionIndex = messages.findLastIndex(
    (message, index) => message.type === "compaction" && message.status === "completed" && index < end,
  )
  return messages.slice(compactionIndex + 1, end)
}

export function contextUsage(
  messages: ReadonlyArray<SessionMessageInfo>,
  models: ReadonlyArray<ModelInfo> | undefined,
  boundary?: string,
) {
  const points = usageMessages(messages, boundary)
    ?.flatMap((message) =>
      message.type === "assistant" && message.tokens !== undefined
        ? [{ tokens: contextTokens(message.tokens), model: message.model }]
        : [],
    )
    .filter((point) => point.tokens > 0)
  if (!points) return
  const last = points.at(-1)
  if (!last) return
  const model = models?.find((model) => model.providerID === last.model.providerID && model.id === last.model.id)
  // Split-window models accept fewer input tokens than their total context; compaction uses the same window.
  const window = model ? model.limit.input || model.limit.context : 0
  return {
    tokens: last.tokens,
    window: window || undefined,
    percent: window ? Math.round((last.tokens / window) * 100) : undefined,
    /** Per-step context totals for the active context, oldest first; the last point is the current one. */
    series: points.map((point) => point.tokens),
  }
}

function contextTokens(tokens: NonNullable<SessionMessageAssistant["tokens"]>) {
  return tokens.input + tokens.output + tokens.reasoning + tokens.cache.read + tokens.cache.write
}

export function formatContextUsage(tokens: number, percent?: number) {
  const value = Locale.number(tokens)
  return percent === undefined ? value : `${value} (${percent}%)`
}
