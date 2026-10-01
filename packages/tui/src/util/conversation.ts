import type { ChannelPost, MailboxInfo } from "@supercode/client"

export type Entry = {
  id: string
  from: string
  text: string
  time: number
  replyTo?: string
  tag?: string
}

export type Line = Entry & { depth: number }

export type Pair = { key: string; a: string; b: string; count: number; last: number }

export type Segment = { text: string; mention?: string }

const MAX_DEPTH = 3

export function display(id: string, names: Readonly<Record<string, string>>) {
  if (id === "user") return "you"
  if (id.startsWith("workflow:")) return "workflow"
  if (id.startsWith("task:")) return "task"
  return names[id] ?? id.slice(-6)
}

export const pairKey = (a: string, b: string) => [a, b].toSorted().join("|")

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

/** Entries in time order with each reply placed under its parent, indented one step per level. */
export function thread(entries: readonly Entry[]): Line[] {
  const ids = new Set(entries.map((item) => item.id))
  const sorted = entries.toSorted((a, b) => a.time - b.time)
  const children = Map.groupBy(
    sorted.filter((item) => item.replyTo && ids.has(item.replyTo)),
    (item) => item.replyTo ?? "",
  )
  const walk = (item: Entry, depth: number): Line[] => [
    { ...item, depth: Math.min(depth, MAX_DEPTH) },
    ...(children.get(item.id) ?? []).flatMap((child) => walk(child, depth + 1)),
  ]
  return sorted.filter((item) => !item.replyTo || !ids.has(item.replyTo)).flatMap((item) => walk(item, 0))
}

export function clock(ms: number) {
  const date = new Date(ms)
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`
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
