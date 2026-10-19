import type { ChannelPost, MailboxInfo } from "@supercode/client"

export type Entry = {
  id: string
  from: string
  text: string
  time: number
  seq?: number
  replyTo?: string
  tag?: string
}

export type Line = Entry & { reply: boolean; parent?: Entry }

export type Pair = { key: string; a: string; b: string; count: number; last: number }

export type Segment = { text: string; mention?: string }

export const HISTORY = 50

export function display(id: string, names: Readonly<Record<string, string>>) {
  if (id === "user") return "you"
  if (id.startsWith("workflow:")) return "workflow"
  if (id.startsWith("task:")) return "task"
  return names[id] ?? id.slice(-6)
}

export const pairKey = (a: string, b: string) => [a, b].toSorted().join("|")

export function pairs(msgs: readonly MailboxInfo[]): Pair[] {
  const grouped = Map.groupBy(msgs, (item) => pairKey(item.from, item.to))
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
  seq: post.seq,
  ...(post.replyTo ? { replyTo: post.replyTo } : {}),
})

export const fromMessage = (msg: MailboxInfo): Entry => ({
  id: msg.id,
  from: msg.from,
  text: msg.text,
  time: msg.time.created,
  ...(msg.replyTo ? { replyTo: msg.replyTo } : {}),
  ...(msg.kind === "request" || msg.kind === "result" ? { tag: msg.kind } : {}),
})

export function mergePosts(prev: readonly ChannelPost[], next: readonly ChannelPost[]) {
  const byID = new Map(prev.map((post) => [post.id, post]))
  next.forEach((post) => byID.set(post.id, post))
  return [...byID.values()].toSorted((a, b) => a.seq - b.seq)
}

export function thread(entries: readonly Entry[]): Line[] {
  const byID = new Map(entries.map((item) => [item.id, item]))
  return entries
    .toSorted((a, b) => (a.seq !== undefined && b.seq !== undefined ? a.seq - b.seq : a.time - b.time))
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

export function segments(text: string, names: Readonly<Record<string, string>>): Segment[] {
  const known = new Set([...Object.keys(names), ...Object.values(names), "channel", "lead", "parent"])
  return text.split(/(@[\w.:-]+)/).flatMap((part) => {
    if (!part) return []
    const token = part.startsWith("@") ? part.slice(1).replace(/[.:-]+$/, "") : ""
    if (!token || !known.has(token)) return [{ text: part }]
    return [{ text: part, mention: names[token] ?? token }]
  })
}

export function unseenAfter(prevLen: number | undefined, len: number, atBottom: boolean, unseen: number) {
  if (prevLen === undefined || len <= prevLen) return unseen
  if (atBottom) return 0
  return unseen + len - prevLen
}
