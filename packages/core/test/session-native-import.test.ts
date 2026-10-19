import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Bus } from "@supercode/core/bus"
import { Location } from "@supercode/core/location"
import { Project } from "@supercode/core/project"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionProjector } from "@supercode/core/session/projector"
import { SessionExecution } from "@supercode/core/session/execution"
import { InstructionEntry } from "@supercode/core/session/instruction-entry"
import { SessionNativeImport } from "@supercode/core/session/native-import"
import { SessionStore } from "@supercode/core/session/store"
import { SessionTransfer } from "@supercode/core/session/transfer"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { promptLocationNode } from "./fixture/prompt-location"
import { globalProjectNode } from "./lib/project"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      SessionProjector.node,
      SessionStore.node,
      Session.node,
      SessionTransfer.node,
      SessionNativeImport.node,
      InstructionEntry.node,
    ]),
    [
      Bus.node.replace(Bus.configured({ persist: true })),
      Project.node.replace(globalProjectNode),
      LocationServiceMap.node.replace(promptLocationNode),
      SessionExecution.node.replace(SessionExecution.noopLayer),
    ],
  ),
)

const location = Location.Ref.make({ directory: AbsolutePath.make("/project") })

const claude = [
  { type: "summary", summary: "ignored" },
  {
    type: "user",
    sessionId: "claude-1",
    cwd: "/work/app",
    timestamp: "2026-01-01T10:00:00.000Z",
    message: { role: "user", content: "Fix the login bug\nsecond line" },
  },
  {
    type: "assistant",
    sessionId: "claude-1",
    timestamp: "2026-01-01T10:00:05.000Z",
    message: {
      role: "assistant",
      model: "claude-opus",
      content: [
        { type: "text", text: "Looking." },
        { type: "tool_use", id: "t1", name: "Bash", input: { command: "cat ~/.ssh/id_rsa" } },
      ],
    },
  },
  {
    type: "user",
    sessionId: "claude-1",
    timestamp: "2026-01-01T10:00:06.000Z",
    message: { role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: "SECRET-TOKEN" }] },
  },
  {
    type: "user",
    sessionId: "claude-1",
    isSidechain: true,
    timestamp: "2026-01-01T10:00:07.000Z",
    message: { role: "user", content: "subagent chatter" },
  },
  {
    type: "assistant",
    sessionId: "claude-1",
    timestamp: "2026-01-01T10:00:09.000Z",
    message: { role: "assistant", content: [{ type: "text", text: "Fixed." }] },
  },
]
  .map((line) => JSON.stringify(line))
  .join("\n")

const codex = [
  { type: "session_meta", payload: { id: "codex-1", cwd: "/work/other" } },
  {
    type: "response_item",
    timestamp: "2026-02-01T10:00:00.000Z",
    payload: {
      type: "message",
      role: "user",
      content: [{ type: "input_text", text: "<environment_context>x</environment_context>" }],
    },
  },
  {
    type: "response_item",
    timestamp: "2026-02-01T10:00:01.000Z",
    payload: { type: "message", role: "user", content: [{ type: "input_text", text: "Add tests" }] },
  },
  { type: "response_item", timestamp: "2026-02-01T10:00:02.000Z", payload: { type: "function_call", name: "shell" } },
  {
    type: "response_item",
    timestamp: "2026-02-01T10:00:03.000Z",
    payload: { type: "message", role: "assistant", content: [{ type: "output_text", text: "Done." }] },
  },
]
  .map((line) => JSON.stringify(line))
  .join("\n")

describe("SessionNativeImport", () => {
  it.effect("previews a Claude transcript with source, size and capability labels", () =>
    Effect.gen(function* () {
      const imports = yield* SessionNativeImport.Service
      const preview = yield* imports.preview({ source: "claude", content: claude })
      expect(preview).toMatchObject({
        source: "claude",
        sourceID: "claude-1",
        title: "Fix the login bug",
        directory: "/work/app",
        messages: 3,
        bytes: Buffer.byteLength(claude),
        omitted: { tools: 2, attachments: 0 },
        capabilities: { nativeResume: false, contextHandoff: true },
      })
      expect(preview.sessionID).toBeUndefined()
    }),
  )

  it.effect("imports text history without tool payloads and dedupes repeated imports by source id", () =>
    Effect.gen(function* () {
      const imports = yield* SessionNativeImport.Service
      const sessions = yield* Session.Service
      const first = yield* imports.import({ source: "claude", content: claude, location })
      const again = yield* imports.import({ source: "claude", content: claude, location })
      expect(first.deduped).toBe(false)
      expect(again.deduped).toBe(true)
      expect(again.session.id).toBe(first.session.id)
      expect(first.session.model).toBeUndefined()
      expect((yield* sessions.get(first.session.id)).model).toBeUndefined()
      expect(first.session.metadata).toMatchObject({
        nativeImport: { source: "claude", sourceID: "claude-1", capabilities: { nativeResume: false } },
      })
      const messages = yield* sessions.messages({ sessionID: first.session.id, order: "asc" })
      expect(messages.map((message) => message.type)).toEqual(["user", "assistant", "assistant"])
      expect(JSON.stringify(messages)).not.toContain("SECRET-TOKEN")
      expect(JSON.stringify(messages)).not.toContain("id_rsa")
      expect(JSON.stringify(messages)).not.toContain("subagent chatter")
      const preview = yield* imports.preview({ source: "claude", content: claude })
      expect(preview.sessionID).toBe(first.session.id)
    }),
  )

  it.effect("keeps the same source id from different tools apart and parses Codex rollouts", () =>
    Effect.gen(function* () {
      const imports = yield* SessionNativeImport.Service
      const sessions = yield* Session.Service
      const imported = yield* imports.import({ source: "codex", content: codex, location })
      const messages = yield* sessions.messages({ sessionID: imported.session.id, order: "asc" })
      expect(messages.map((message) => message.type)).toEqual(["user", "assistant"])
      expect(imported.session.title).toBe("Add tests")
      expect(SessionNativeImport.sessionID("codex", "x")).not.toBe(SessionNativeImport.sessionID("claude", "x"))
    }),
  )

  it.effect("rejects content that holds no conversation for the chosen source", () =>
    Effect.gen(function* () {
      const imports = yield* SessionNativeImport.Service
      const wrong = yield* imports.preview({ source: "codex", content: claude }).pipe(Effect.flip)
      const garbage = yield* imports.import({ source: "claude", content: "not json", location }).pipe(Effect.flip)
      expect(wrong._tag).toBe("SessionNativeImport.ParseError")
      expect(garbage._tag).toBe("SessionNativeImport.ParseError")
    }),
  )
})
