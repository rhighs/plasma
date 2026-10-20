import type { SessionInfo, SessionMessageInfo, SessionNativeImportPreview } from "@supercode/client"
import { describe, expect, it, vi } from "vitest"
import { nativeCapabilityLines, nativeImportedSession, previewNativeFile } from "./nativeHistory"
import { newSession } from "./session"

const preview = (over: Partial<SessionNativeImportPreview> = {}): SessionNativeImportPreview => ({
  source: "codex",
  sourceID: "s",
  messages: 2,
  bytes: 10,
  omitted: { tools: 3, attachments: 1 },
  capabilities: { nativeResume: false, contextHandoff: true },
  ...over,
})

describe("native history", () => {
  it("falls back to the next source and keeps the first accepted preview", async () => {
    const api = {
      preview: vi.fn(async (source: "claude" | "codex") => {
        if (source === "claude") throw new Error("No claude conversation found in this file")
        return preview()
      }),
    }
    expect((await previewNativeFile(api, "x")).source).toBe("codex")
    expect(api.preview.mock.calls.map((call) => call[0])).toEqual(["claude", "codex"])
  })

  it("names every rejection when no source accepts the file", async () => {
    const api = {
      preview: vi.fn(async (source: string) => {
        throw new Error(`no ${source}`)
      }),
    }
    await expect(previewNativeFile(api, "x")).rejects.toThrow(
      "Not a Claude Code or Codex transcript (no claude; no codex)",
    )
  })

  it("labels continuation honestly and reports omitted content", () => {
    const lines = nativeCapabilityLines(preview())
    expect(lines.join("\n")).toContain("cannot be resumed in Codex")
    expect(lines.join("\n")).toContain("history as context")
    expect(lines.join("\n")).toContain("3 tool entries and 1 attachments")
    expect(nativeCapabilityLines(preview({ omitted: { tools: 0, attachments: 0 } }))).toHaveLength(3)
  })

  it("builds a session from the imported transcript with server message ids", () => {
    const messages = [
      { id: "msg_1", type: "user", text: "hello", time: { created: 5 } },
      {
        id: "msg_2",
        type: "assistant",
        content: [
          { type: "text", text: "hi" },
          { type: "reasoning", text: "x" },
        ],
        time: { created: 6 },
      },
      { id: "msg_3", type: "assistant", content: [], time: { created: 7 } },
    ] as unknown as SessionMessageInfo[]
    const session = nativeImportedSession(newSession("supercode", "/repo", "m"), {
      session: { id: "ses_x", title: "Imported chat" } as SessionInfo,
      messages,
    })
    expect(session.providerSessionId).toBe("ses_x")
    expect(session.title).toBe("Imported chat")
    expect(session.blocks).toEqual([
      { id: "msg_1", role: "user", text: "hello", startedAt: 5, providerTurnId: "msg_1" },
      { id: "msg_2", role: "assistant", text: "hi" },
    ])
  })
})
