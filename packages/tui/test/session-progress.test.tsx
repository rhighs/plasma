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
      tool("g1", "grep", {
        status: "completed",
        input: { pattern: "retry" },
        content: text,
        metadata: { matches: 14 },
      }),
      { type: "text", text: "Found it." },
      tool("e1", "edit", {
        status: "completed",
        input: { path: "src/x.ts" },
        content: text,
        metadata: {
          files: [{ type: "update", file: "src/x.ts", patch: "@@ -1 +1 @@\n-a\n+b\n", additions: 6, deletions: 1 }],
        },
      }),
      tool("s1", "bash", { status: "completed", input: { command: "bun test" }, content: text, metadata: { exit: 0 } }),
      tool("s2", "bash", {
        status: "completed",
        input: { command: "bun run lint" },
        content: text,
        metadata: { exit: 1 },
      }),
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

async function render(
  width: number,
  history: SessionMessageInfo[],
  ready: (frame: string) => boolean,
  verify: (frame: string) => void,
  config: Record<string, unknown> = {},
) {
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
    if (url.pathname === `/api/session/${session.id}/message`) return json({ data: history.toReversed(), cursor: {} })
    if (url.pathname === `/api/session/${session.id}/inbox` || url.pathname === `/api/session/${session.id}/permission`)
      return json({ data: [] })
  }, createEventStream())
  const server = Bun.serve({ port: 0, idleTimeout: 0, fetch: (request) => calls.fetch(request) })
  const { run } = await import("../src/app")
  const task = Effect.runPromise(
    run({
      app: { name: "test", version: "test", channel: "test" },
      server: { endpoint: { url: server.url.toString() } },
      config: {
        get: async () => ({ animations: false, tabs: { enabled: false }, ...config }),
        update: async () => ({}),
      },
      packages: { prepare: async () => ({ directory: "" }) },
      args: { sessionID: session.id },
      terminalHandoff: async () => ({ renderer: setup.renderer, mode: "dark", complete: () => {} }),
      log: () => {},
    }).pipe(Effect.provide(Global.layerWith({ state: state.path })), Effect.provide(FileSystem.layerNoop({}))),
  )
  try {
    const frame = await setup.waitForFrame(ready)
    console.log(`--- session @${width}\n${frame}`)
    verify(frame)
  } finally {
    setup.renderer.destroy()
    await task
    await server.stop()
  }
}

/** A turn whose only visible step is the reasoning row: the transcript shows "Thinking". */
const thinking: SessionMessageInfo[] = [
  { type: "user", id: "msg_u4", text: "weigh it", time: { created: 6 } },
  {
    type: "assistant",
    id: "msg_a4",
    agent: "build",
    model,
    time: { created: 7 },
    content: [{ type: "reasoning", text: "weighing the options", time: { created: 7 } }],
  },
]

const liveLine = (frame: string) => frame.split("\n").find((line) => line.includes("ctrl+c interrupt"))!

test("finished tools read as one-line cells and the running turn shows one live line", async () => {
  const ready = (frame: string) => frame.includes("ctrl+c interrupt") && frame.includes("Looks fine.")
  const verify = (frame: string) => {
    expect(frame).toContain('Read a.ts, b.ts · Searched "retry" · 14 hits')
    expect(frame).toContain("× 3 tools · 2 commands, 1 edit")
    expect(frame).toContain("◐ editing src/auth.ts")
    // The transcript's running tool row already says what the step is doing; the live line keeps to
    // the meta strip instead of repeating the verb.
    expect(liveLine(frame)).toContain("↓3.1k · $1.23 · ctrl+c interrupt")
    expect(liveLine(frame)).not.toContain("editing")
    // A finished turn leaves no footer line: the model, duration and tok/s are gone from it for good.
    expect(frame).not.toContain("Plan · fixture/fixture")
    expect(frame).not.toContain("fixture/fixture")
    expect(frame).not.toContain("Build ·")
    expect(frame).not.toContain("--- a/")
  }
  await render(120, messages, ready, verify)
  await render(80, messages, ready, verify)
}, 60_000)

// The removed footer carried the model, the elapsed time and tok/s. The live line keeps its own
// elapsed clock and output count while the turn runs, and session.tps still gates the status speed.
test("the live line keeps elapsed and tokens while running and tps gates the status speed", async () => {
  const started = Date.now() - 62_000
  const streaming: SessionMessageInfo[] = [
    { type: "user", id: "msg_stream_u", text: "keep going", time: { created: started } },
    {
      type: "assistant",
      id: "msg_stream_a",
      agent: "build",
      model,
      time: { created: started, streamed: started + 30_000 },
      tokens: { input: 0, output: 3_000, reasoning: 100, cache: { read: 0, write: 0 } },
      content: [{ type: "text", text: "Streaming the answer." }],
    },
  ]
  const ready = (frame: string) => frame.includes("ctrl+c interrupt") && frame.includes("Streaming the answer.")
  await render(
    120,
    streaming,
    ready,
    (frame) => {
      expect(liveLine(frame)).toMatch(/↓3\.1k · \$1\.23 · 1m\d\d · ctrl\+c interrupt/)
      expect(frame).toContain("103 tok/s")
    },
    { animations: true },
  )
  await render(
    120,
    streaming,
    ready,
    (frame) => {
      expect(liveLine(frame)).toMatch(/↓3\.1k · \$1\.23 · 1m\d\d · ctrl\+c interrupt/)
      expect(frame).not.toContain("tok/s")
    },
    { animations: true, session: { tps: false } },
  )
}, 60_000)

test("a thinking turn shows its Thinking row and no activity on the live line", async () => {
  await render(
    120,
    thinking,
    (frame) => frame.includes("ctrl+c interrupt") && frame.includes("Thinking"),
    (frame) => {
      expect(frame).toContain("⋯ Thinking")
      expect(liveLine(frame)).not.toContain("thinking")
    },
  )
}, 60_000)
