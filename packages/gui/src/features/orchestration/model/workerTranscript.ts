import type { SessionMessageInfo } from "@supercode/client"

export type TranscriptRow = {
  id: string
  kind: "user" | "assistant" | "reasoning" | "tool" | "note"
  text: string
  tool?: { name: string; status: "streaming" | "running" | "completed" | "error" }
}

const CLIP = 600

const clip = (text: string) => (text.length > CLIP ? `${text.slice(0, CLIP)}...` : text)

export function transcriptRows(messages: readonly SessionMessageInfo[]): TranscriptRow[] {
  return messages.flatMap((msg): TranscriptRow[] => {
    if (msg.type === "user") return [{ id: msg.id, kind: "user", text: msg.text }]
    if (msg.type === "synthetic") return [{ id: msg.id, kind: "note", text: msg.description ?? msg.text }]
    if (msg.type !== "assistant") return []
    const rows = msg.content.flatMap((part, idx): TranscriptRow[] => {
      const id = `${msg.id}:${idx}`
      if (part.type === "text") return part.text ? [{ id, kind: "assistant", text: part.text }] : []
      if (part.type === "reasoning") return part.text ? [{ id, kind: "reasoning", text: part.text }] : []
      const state = part.state
      const out =
        state.status === "completed"
          ? state.content.flatMap((item) => (item.type === "text" ? [item.text] : [item.name ?? item.uri])).join("\n")
          : state.status === "error"
            ? state.error.message
            : ""
      return [{ id, kind: "tool", text: clip(out), tool: { name: part.name, status: state.status } }]
    })
    return msg.error ? [...rows, { id: `${msg.id}:error`, kind: "note", text: msg.error.message }] : rows
  })
}
