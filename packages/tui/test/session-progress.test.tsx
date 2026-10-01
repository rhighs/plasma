import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { Effect, FileSystem } from "effect"
import { Global } from "@supercode/util/global"
import type { SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import { createEventStream, createFetch, directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"

const model = { providerID: "fixture", id: "fixture" }
const done = { created: 1, ran: 1, completed: 2 }
const text = [{ type: "text" as const, text: "" }] as [{ type: "text"; text: string }]

const tool = (id: string, name: string, state: SessionMessageAssistantTool["state"]): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name,
  state,
  time: state.status === "running" ? { created: 1, ran: 1 } : done,
})

const messages: SessionMessageInfo[] = [
  { type: "user", id: "msg_u1", text: "fix the flaky auth test", time: { created: 0 } },
  {
    type: "assistant",
    id: "msg_a1",
    agent: "build",
    model,
    finish: "stop",
    time: { created: 1, completed: 2 },
    content: [
      tool("r1", "read", { status: "completed", input: { path: "a.ts" }, content: text, metadata: {} }),
      tool("r2", "read", { status: "completed", input: { path: "b.ts" }, content: text, metadata: {} }),
      tool("g1", "grep", { status: "completed", input: { pattern: "retry" }, content: text, metadata: { matches: 14 } }),
      { type: "text", text: "Found it." },
      tool("e1", "edit", {
        status: "completed",
        input: { path: "src/x.ts" },
        content: text,
        metadata: { files: [{ type: "update", file: "src/x.ts", patch: "@@ -1 +1 @@\n-a\n+b\n", additions: 6, deletions: 1 }] },
      }),
      tool("s1", "bash", { status: "completed", input: { command: "bun test" }, content: text, metadata: { exit: 0 } }),
      tool("s2", "bash", { status: "completed", input: { command: "bun run lint" }, content: text, metadata: { exit: 1 } }),
    ],
  },
  { type: "user", id: "msg_u2", text: "review it", time: { created: 3 } },
  {
    type: "assistant",
    id: "msg_a2",
    agent: "plan",
    model,
    finish: "stop",
    time: { created: 4, completed: 5 },
    content: [{ type: "text", text: "Looks fine." }],
  },
  { type: "user", id: "msg_u3", text: "now the auth module", time: { created: 6 } },
  {
    type: "assistant",
    id: "msg_a3",
    agent: "build",
    model,
    time: { created: 7 },
    tokens: { input: 0, output: 3_000, reasoning: 100, cache: { read: 0, write: 0 } },
    content: [tool("e2", "edit", { status: "running", input: { path: "src/auth.ts" }, metadata: {} })],
  },
]

async function render(width: number) {
  await using state = await tmpdir()
  const setup = await createTestRenderer({ width, height: 44, useThread: false, kittyKeyboard: true })
  setup.renderer.start()
  const session = {
    id: "ses_progress",
    title: "Progress",
    projectID: "proj_test",
    location: { directory },
    cost: 1.23,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const calls = createFetch((url) => {
    if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
    if (url.pathname === "/api/session/active") return json({ data: { [session.id]: {} } })
    if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
    if (url.pathname === `/api/session/${session.id}/message`) return json({ data: messages.toReversed(), cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox` || url.pathname === `/api/session/${session.id}/permission`)
      return json({ data: [] })
  }, createEventStream())
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: { get: async () => ({ animations: false, tabs: { enabled: false } }), update: async () => ({}) },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    const frame = await setup.waitForFrame((frame) => frame.includes("ctrl+c interrupt") && frame.includes("Looks fine."))
    console.log(`--- session @${width}\n${frame}`)
    expect(frame).toContain('• Read a.ts, b.ts · Searched "retry" · 14 hits')
    expect(frame).toContain("• Edited src/x.ts (+6 -1)")
    expect(frame).toContain("• Ran bun test · exit 0")
    expect(frame).toContain("× Ran bun run lint · exit 1")
    expect(frame).toContain("◆ Working · editing src/auth.ts")
    expect(frame).toContain("◆ Working · editing src/auth.ts · ↓3.1k · $1.23 · ctrl+c interrupt")
    expect(frame).toContain("Plan · fixture/fixture")
    expect(frame).not.toContain("Build ·")
    expect(frame).not.toContain("--- a/")
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}

test("finished tools read as one-line cells and the running turn shows one live line", async () => {
  await render(120)
  await render(80)
}, 60_000)
