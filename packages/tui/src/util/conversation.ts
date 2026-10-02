import type { ChannelPost, MailboxInfo } from "@supercode/client"

export type Entry = {
  id: string
  from: string
  text: string
  time: number
  replyTo?: string
  tag?: string
}

export type Line = Entry & { reply: boolean; parent?: Entry }

export type Pair = { key: string; a: string; b: string; count: number; last: number }

export type Segment = { text: string; mention?: string }

export function display(id: string, names: Readonly<Record<string, string>>) {
  if (id === "user") return "you"
  if (id.startsWith("workflow:")) return "workflow"
  if (id.startsWith("task:")) return "task"
  return names[id] ?? id.slice(-6)
}

export const pairKey = (a: string, b: string) => [a, b].toSorted().join("|")

/** Members with a turn in flight, named for the typing line; the viewer's own Session never counts. */
export function typingMembers(
  members: readonly string[],
  names: Readonly<Record<string, string>>,
  status: (sessionID: string) => "idle" | "running",
  self?: string,
) {
  return members.filter((id) => id !== self && status(id) === "running").map((id) => display(id, names))
}

/** Direct conversations as sender/recipient pairs named in the order they started, newest activity first. */
export function pairs(messages: readonly MailboxInfo[]): Pair[] {
  const grouped = Map.groupBy(messages, (item) => pairKey(item.from, item.to))
  return [...grouped.entries()]
    .map(([key, items]) => {
      const sorted = items.toSorted((x, y) => x.time.created - y.time.created)
      const first = sorted[0]!
      return { key, a: first.from, b: first.to, count: items.length, last: sorted.at(-1)!.time.created }
    })
    .toSorted((x, y) => y.last - x.last)
}

export const fromPost = (post: ChannelPost): Entry => ({
  id: post.id,
  from: post.from,
  text: post.text,
  time: post.time.created,
  ...(post.replyTo ? { replyTo: post.replyTo } : {}),
})

export const fromMessage = (message: MailboxInfo): Entry => ({
  id: message.id,
  from: message.from,
  text: message.text,
  time: message.time.created,
  ...(message.replyTo ? { replyTo: message.replyTo } : {}),
  ...(message.kind === "request" || message.kind === "result" ? { tag: message.kind } : {}),
})

/**
 * Entries in time order, so new activity always lands at the bottom. A reply quotes its parent unless
 * the parent is the line directly above it.
 */
export function thread(entries: readonly Entry[]): Line[] {
  const byID = new Map(entries.map((item) => [item.id, item]))
  return entries
    .toSorted((a, b) => a.time - b.time)
    .map((item, idx, sorted) => {
      const parent = item.replyTo ? byID.get(item.replyTo) : undefined
      if (!parent) return { ...item, reply: false }
      return sorted[idx - 1]?.id === parent.id ? { ...item, reply: true } : { ...item, reply: true, parent }
    })
}

export function clock(ms: number, now = Date.now()) {
  const date = new Date(ms)
  const pad = (n: number) => String(n).padStart(2, "0")
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`
  if (date.toDateString() === new Date(now).toDateString()) return time
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${time}`
}

export function excerpt(text: string, size: number) {
  const flat = text.replace(/\s+/g, " ").trim()
  return flat.length > size ? `${flat.slice(0, size - 1)}…` : flat
}

/** Splits text around `@name` mentions that resolve to a known session, name or broadcast word. */
export function segments(text: string, names: Readonly<Record<string, string>>): Segment[] {
  const known = new Set([...Object.keys(names), ...Object.values(names), "channel", "lead", "parent"])
  return text.split(/(@[\w.:-]+)/).flatMap((part) => {
    if (!part) return []
    const token = part.startsWith("@") ? part.slice(1).replace(/[.:-]+$/, "") : ""
    if (!token || !known.has(token)) return [{ text: part }]
    return [{ text: part, mention: names[token] ?? token }]
  })
}

/** A stable palette slot for a display name, so each agent keeps its color everywhere. */
export function hue(name: string, size: number) {
  if (size <= 0) return 0
  const sum = [...name].reduce((acc, char) => (acc * 31 + char.charCodeAt(0)) >>> 0, 7)
  return sum % size
}
