import type { SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import { reasoningContent } from "../../context/thinking"

export type SearchSource = "prompt" | "reply" | "reasoning" | "tool" | "shell"

export type SearchEntry = {
  readonly messageID: string
  /** Transcript part identity, matching the row projection: "message", `text:<ordinal>`, `reasoning:<ordinal>` or a tool call ID. */
  readonly partID: string
  readonly source: SearchSource
  readonly label: string
  readonly created: number
  readonly order: number
  readonly text: string
  readonly folded: string
}

export type SearchHit = { readonly entry: SearchEntry; readonly index: number }

export type SearchIndex = ReturnType<typeof createSearchIndex>

// Prompts and replies are searched nearly in full; tool and shell output only near their start.
const TEXT_LIMIT = 20_000
const OUTPUT_LIMIT = 2_000

/**
 * Text index for one session. Settled messages are extracted once and later reads of them are skipped, so a query
 * only scans prepared lowercase text. A query that extends the previous one filters the previous hits unless the
 * index changed in between.
 */
export function createSearchIndex() {
  const entries = new Map<string, readonly SearchEntry[]>()
  const settled = new Set<string>()
  const history = { cursor: undefined as string | undefined, complete: false }
  let generation = 0
  let last: { query: string; generation: number; hits: SearchHit[] } | undefined

  return {
    /** Paging state for history older than the client store's window, kept so a reopened search resumes. */
    history,
    get size() {
      return entries.size
    },
    add(messages: readonly SessionMessageInfo[]) {
      messages.forEach((message) => {
        if (settled.has(message.id)) return
        const next = searchEntries(message)
        if (isSettled(message)) settled.add(message.id)
        const previous = entries.get(message.id) ?? []
        entries.set(message.id, next)
        if (previous.length === next.length && previous.every((entry, index) => entry.text === next[index].text)) return
        generation++
      })
    },
    search(query: string): SearchHit[] {
      const needle = query.trim().toLowerCase()
      if (!needle) return []
      const pool =
        last && last.generation === generation && needle.includes(last.query)
          ? last.hits.map((hit) => hit.entry)
          : [...entries.values()].flat()
      const hits = pool
        .flatMap((entry) => {
          const index = entry.folded.indexOf(needle)
          return index === -1 ? [] : [{ entry, index }]
        })
        .sort(
          (a, b) =>
            b.entry.created - a.entry.created ||
            (a.entry.messageID === b.entry.messageID ? 0 : a.entry.messageID < b.entry.messageID ? 1 : -1) ||
            b.entry.order - a.entry.order,
        )
      last = { query: needle, generation, hits }
      return hits
    },
  }
}

export function searchEntries(message: SessionMessageInfo): SearchEntry[] {
  if (message.type === "user") return entry(message, "message", "prompt", "You", 0, message.text, TEXT_LIMIT)
  if (message.type === "shell")
    return entry(
      message,
      "message",
      "shell",
      "Shell",
      0,
      `${message.command}\n${message.output?.output ?? ""}`,
      OUTPUT_LIMIT,
    )
  if (message.type !== "assistant") return []
  // Reasoning stays part of the index even though hidden transcripts show no
  // thought row: a hit opens the group it belongs to and reveals the match.
  const ordinals = { text: 0, reasoning: 0 }
  return message.content.flatMap((part, order) => {
    if (part.type === "text")
      return entry(message, `text:${ordinals.text++}`, "reply", "Assistant", order, part.text, TEXT_LIMIT)
    if (part.type === "reasoning")
      return entry(
        message,
        `reasoning:${ordinals.reasoning++}`,
        "reasoning",
        "Reasoning",
        order,
        reasoningContent(part),
        TEXT_LIMIT,
      )
    if (part.type === "tool") return entry(message, part.id, "tool", part.name, order, toolText(part), OUTPUT_LIMIT)
    return []
  })
}

export function searchKey(entry: SearchEntry) {
  return `${entry.messageID}/${entry.partID}`
}

/** A one-line excerpt around the match, with whitespace collapsed. */
export function searchSnippet(hit: SearchHit, needleLength: number, context = 24) {
  const text = hit.entry.text
  const index = Math.min(hit.index, text.length)
  const start = Math.max(0, index - context)
  const flat = (value: string) => value.replace(/\s+/g, " ")
  return {
    before: (start > 0 ? "…" : "") + flat(text.slice(start, index)).trimStart(),
    match: flat(text.slice(index, index + needleLength)),
    after: flat(text.slice(index + needleLength, index + needleLength + 200)),
  }
}

function entry(
  message: SessionMessageInfo,
  partID: string,
  source: SearchSource,
  label: string,
  order: number,
  text: string,
  limit: number,
): SearchEntry[] {
  if (!text.trim()) return []
  const value = text.slice(0, limit)
  return [
    {
      messageID: message.id,
      partID,
      source,
      label,
      created: message.time.created,
      order,
      text: value,
      folded: value.toLowerCase(),
    },
  ]
}

function toolText(part: SessionMessageAssistantTool) {
  if (part.state.status === "streaming") return ""
  const input = Object.values(part.state.input).filter((value): value is string => typeof value === "string")
  const error = part.state.status === "error" ? [part.state.error.message] : []
  const output =
    part.state.status === "completed" || part.state.status === "error"
      ? (part.state.content ?? []).flatMap((content) => (content.type === "text" ? [content.text] : []))
      : []
  return [...input, ...error, ...output].join("\n")
}

function isSettled(message: SessionMessageInfo) {
  if (message.type === "assistant") return message.time.completed !== undefined
  if (message.type === "shell") return message.status !== "running"
  return true
}
