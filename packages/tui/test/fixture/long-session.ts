import type { SessionMessageInfo } from "@supercode/client"
import { directory, json } from "./tui-client"

export const longSession = {
  id: "ses_long",
  title: "Long session",
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

/** Chronological prompt/reply pairs; `extra` adds content to a pair's assistant message. */
export function longSessionMessages(
  pairs: number,
  extra: (index: number) => Extract<SessionMessageInfo, { type: "assistant" }>["content"] = () => [],
) {
  return Array.from({ length: pairs }, (_, index): SessionMessageInfo[] => {
    const label = String(index + 1).padStart(2, "0")
    return [
      { type: "user", id: `msg_${label}a`, text: `Prompt ${label}`, time: { created: index * 10 } },
      {
        type: "assistant",
        id: `msg_${label}b`,
        agent: "build",
        model: { providerID: "fixture", id: "fixture" },
        time: { created: index * 10 + 1, completed: index * 10 + 2 },
        finish: "stop",
        content: [...extra(index), { type: "text", text: `Reply ${label}` }],
      },
    ]
  }).flat()
}

/** Serves `GET /api/session/:id/message` with the server's newest-first paging, type filter and opaque cursors. */
export function messagePage(messages: SessionMessageInfo[], url: URL) {
  const type = url.searchParams.get("type")
  const limit = Number(url.searchParams.get("limit") ?? 50)
  const start = Number(url.searchParams.get("cursor") ?? 0)
  const ordered = (type ? messages.filter((message) => message.type === type) : messages).toReversed()
  const end = start + limit
  return json({ data: ordered.slice(start, end), cursor: end < ordered.length ? { next: String(end) } : {} })
}

export function longSessionFetch(messages: SessionMessageInfo[], requests: URL[]) {
  return (url: URL) => {
    if (url.pathname === "/api/session") return json({ data: [longSession], cursor: {} })
    if (url.pathname === `/api/session/${longSession.id}`) return json({ data: longSession })
    if (url.pathname === `/api/session/${longSession.id}/message`) {
      requests.push(url)
      return messagePage(messages, url)
    }
    if (
      url.pathname === `/api/session/${longSession.id}/inbox` ||
      url.pathname === `/api/session/${longSession.id}/permission`
    )
      return json({ data: [] })
  }
}
