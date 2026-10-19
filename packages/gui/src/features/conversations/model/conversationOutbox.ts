import type { ChannelPost } from "@supercode/client"

export type Intent = {
  id: string
  sessionID: string
  channelID: string
  text: string
  replyTo?: string
  state: "sending" | "unknown" | "refused"
  error?: string
}

export type Outcome = { kind: "known"; post: ChannelPost } | { kind: "refused"; error: string } | { kind: "unknown" }

export type OutboxStore = { read(): string | null; write(val: string): void }

export type OutboxApi = {
  post(input: {
    sessionID: string
    channelID: string
    id: string
    text: string
    replyTo?: string
  }): Promise<ChannelPost>
  posts(input: { sessionID: string; channelID: string; last?: number }): Promise<ChannelPost[]>
}

const KEY = "supercode.conversations.outbox"

export const browserOutboxStore = (): OutboxStore => ({
  read: () => {
    try {
      return localStorage.getItem(KEY)
    } catch {
      return null
    }
  },
  write: (val) => {
    try {
      localStorage.setItem(KEY, val)
    } catch {
      return
    }
  },
})

export const newPostID = () => `chp_${crypto.randomUUID().replaceAll("-", "")}`

const isIntent = (val: unknown): val is Intent =>
  typeof val === "object" &&
  val !== null &&
  "id" in val &&
  typeof val.id === "string" &&
  "sessionID" in val &&
  typeof val.sessionID === "string" &&
  "channelID" in val &&
  typeof val.channelID === "string" &&
  "text" in val &&
  typeof val.text === "string"

function parseJson(raw: string): unknown {
  try {
    return JSON.parse(raw)
  } catch {
    return undefined
  }
}

export function loadIntents(store: OutboxStore): Intent[] {
  const raw = store.read()
  if (!raw) return []
  const parsed = parseJson(raw)
  if (!Array.isArray(parsed)) return []
  return parsed
    .filter(isIntent)
    .map((item) => (item.state === "refused" ? item : { ...item, state: "unknown" as const }))
}

export function saveIntents(store: OutboxStore, intents: readonly Intent[]) {
  store.write(JSON.stringify(intents))
}

export function classify(err: unknown): { kind: "refused"; error: string } | { kind: "unknown" } {
  if (err instanceof Error && "_tag" in err && typeof err._tag === "string")
    return { kind: "refused", error: err.message }
  return { kind: "unknown" }
}

export const deliver = (api: OutboxApi, intent: Intent): Promise<Outcome> =>
  api
    .post({
      sessionID: intent.sessionID,
      channelID: intent.channelID,
      id: intent.id,
      text: intent.text,
      ...(intent.replyTo ? { replyTo: intent.replyTo } : {}),
    })
    .then((post): Outcome => ({ kind: "known", post }))
    .catch(classify)

export async function reconcile(api: OutboxApi, intent: Intent): Promise<Outcome> {
  const posts = await api
    .posts({ sessionID: intent.sessionID, channelID: intent.channelID, last: 200 })
    .catch(() => undefined)
  const found = posts?.find((post) => post.id === intent.id)
  return found ? { kind: "known", post: found } : { kind: "unknown" }
}

export function enqueue(
  intents: readonly Intent[],
  input: Pick<Intent, "sessionID" | "channelID" | "text" | "replyTo">,
  id = newPostID(),
) {
  const intent: Intent = { id, ...input, state: "sending" }
  return { intents: [...intents, intent], intent }
}

export function settle(intents: readonly Intent[], id: string, outcome: Outcome): Intent[] {
  if (outcome.kind === "known") return intents.filter((item) => item.id !== id)
  return intents.map((item) => {
    if (item.id !== id) return item
    if (outcome.kind === "refused") return { ...item, state: "refused" as const, error: outcome.error }
    return { ...item, state: "unknown" as const }
  })
}

export const discard = (intents: readonly Intent[], id: string) => intents.filter((item) => item.id !== id)

export const resend = (intents: readonly Intent[], id: string) =>
  intents.map((item) => (item.id === id && item.state === "unknown" ? { ...item, state: "sending" as const } : item))
