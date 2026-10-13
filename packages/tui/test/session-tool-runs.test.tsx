import { expect, test } from "bun:test"
import type { SessionMessageAssistant, SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import type { Config } from "../src/config"
import { append, type SessionRow } from "../src/routes/session/grouping/session"
import { reduceSessionRows } from "../src/routes/session/rows"
import { createAppFixture } from "./fixture/app"
import { directory, json } from "./fixture/tui-client"

const model = { id: "fixture", providerID: "fixture" }
const done = { created: 1, ran: 1, completed: 2 }

const shell = (id: string, command: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "shell",
  state: { status: "completed", input: { command }, content: [{ type: "text", text: "" }], metadata: { exit: 0 } },
  time: done,
})

const thought = (text: string) => ({ type: "reasoning" as const, text, time: { created: 1, completed: 2 } })

const assistant = (
  id: string,
  content: SessionMessageAssistant["content"],
  finish: "stop" | "tool-calls",
  agent = "build",
): SessionMessageAssistant => ({
  type: "assistant",
  id,
  agent,
  model,
  finish,
  time: { created: 1, completed: 2 },
  content,
})

const user = (id: string, text: string, created: number): SessionMessageInfo => ({
  type: "user",
  id,
  text,
  time: { created },
})

function partChild(messageID: string, partID: string) {
  return { type: "entry" as const, entry: { type: "part" as const, ref: { messageID, partID } }, size: 1 as const }
}

function reasoningChild(messageID: string, partID: string) {
  // Nested groups carry no completion flag of their own; the view derives it.
  return {
    type: "group" as const,
    kind: "reasoning" as const,
    size: 1 as const,
    children: [partChild(messageID, partID)],
  }
}

// Three steps of shell work with no visible content between them read as one run, and the
// run keeps one footer: the last step's, not one per message.
test("tool parts across assistant messages join one run behind a single footer", () => {
  const messages: SessionMessageInfo[] = [
    user("u1", "Ship it", 0),
    assistant("a1", [shell("s1", "ls"), shell("s2", "pwd")], "stop"),
    assistant("a2", [shell("s3", "git status"), shell("s4", "git log")], "stop"),
    assistant("a3", [shell("s5", "bun test")], "stop"),
  ]

  expect(reduceSessionRows(messages)).toEqual([
    { type: "message", messageID: "u1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 5,
      children: [
        partChild("a1", "s1"),
        partChild("a1", "s2"),
        partChild("a2", "s3"),
        partChild("a2", "s4"),
        partChild("a3", "s5"),
      ],
    },
    { type: "assistant-footer", messageID: "a3" },
  ])
})

test("a text part in the middle splits the run", () => {
  const messages: SessionMessageInfo[] = [
    user("u1", "Ship it", 0),
    assistant("a1", [shell("s1", "ls"), shell("s2", "pwd")], "stop"),
    assistant("a2", [{ type: "text", text: "Between" }, shell("s3", "bun test")], "stop"),
  ]

  expect(reduceSessionRows(messages)).toEqual([
    { type: "message", messageID: "u1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 2,
      children: [partChild("a1", "s1"), partChild("a1", "s2")],
    },
    { type: "assistant-footer", messageID: "a1" },
    { type: "part", ref: { messageID: "a2", partID: "text:0" } },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 1,
      children: [partChild("a2", "s3")],
    },
    { type: "assistant-footer", messageID: "a2" },
  ])
})

// A settled thought renders no row while reasoning is hidden, so it must not end the run.
// With reasoning shown it renders its own row and does end it.
test("hidden reasoning nests inside the run and shown reasoning splits it", () => {
  const messages: SessionMessageInfo[] = [
    user("u1", "Ship it", 0),
    assistant("a1", [thought("Plan"), shell("s1", "ls")], "tool-calls"),
    assistant("a2", [shell("s2", "pwd")], "stop"),
  ]

  expect(reduceSessionRows(messages)).toEqual([
    { type: "message", messageID: "u1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 3,
      children: [reasoningChild("a1", "reasoning:0"), partChild("a1", "s1"), partChild("a2", "s2")],
    },
    { type: "assistant-footer", messageID: "a2" },
  ])

  expect(reduceSessionRows(messages, new Set(), false, "medium", "shown")).toEqual([
    { type: "message", messageID: "u1" },
    { type: "group", kind: "reasoning", completed: true, size: 1, children: [partChild("a1", "reasoning:0")] },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 2,
      children: [partChild("a1", "s1"), partChild("a2", "s2")],
    },
    { type: "assistant-footer", messageID: "a2" },
  ])
})

test("a reasoning-only step does not split the run while reasoning is hidden", () => {
  const messages: SessionMessageInfo[] = [
    user("u1", "Ship it", 0),
    assistant("a1", [shell("s1", "ls")], "tool-calls"),
    assistant("a2", [thought("Next: run the tests")], "tool-calls"),
    assistant("a3", [shell("s2", "bun test")], "stop"),
  ]

  expect(reduceSessionRows(messages)).toEqual([
    { type: "message", messageID: "u1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 3,
      children: [partChild("a1", "s1"), reasoningChild("a2", "reasoning:0"), partChild("a3", "s2")],
    },
    { type: "assistant-footer", messageID: "a3" },
  ])
  expect(reduceSessionRows(messages, new Set(), false, "medium", "shown").map((row) => row.type)).toEqual([
    "message",
    "group",
    "group",
    "group",
    "assistant-footer",
  ])
})

// The live path appends one part at a time; a part that continues the run joins the group
// the trailing footer follows instead of opening a second run after it.
test("a live part continues the run behind a trailing footer", () => {
  const rows: SessionRow[] = []
  append(rows, { messageID: "a1", partID: "s1" }, { type: "tool", name: "shell" })
  const group = rows[0]
  if (group.type !== "group") throw new Error("Expected a tools group")
  group.completed = true
  rows.push({ type: "assistant-footer", messageID: "a1" })

  append(rows, { messageID: "a2", partID: "s2" }, { type: "tool", name: "shell" })

  expect(rows).toHaveLength(2)
  expect(rows[1]).toEqual({ type: "assistant-footer", messageID: "a1" })
  expect(group.size).toBe(2)
  expect(group.completed).toBe(false)
})

// Only a part that continues a run goes before the footer; a part with no run before it
// appends after the footer, in order.
test("a live part with no run before it appends after a trailing footer", () => {
  const rows: SessionRow[] = [{ type: "assistant-footer", messageID: "a1" }]
  append(rows, { messageID: "a2", partID: "s1" }, { type: "tool", name: "shell" })

  expect(rows).toEqual([
    { type: "assistant-footer", messageID: "a1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: false,
      size: 1,
      children: [partChild("a2", "s1")],
    },
  ])
})

const session = {
  id: "ses_tool_runs",
  title: "Tool runs",
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

const messages: SessionMessageInfo[] = [
  user("u1", "first pass", 0),
  // One run: three steps of shell work, each closing its own step, with a thought hidden in the middle.
  assistant("a1", [shell("s1", "ls"), shell("s2", "pwd")], "stop", "explore"),
  assistant("a2", [thought("Plan the next command"), shell("s3", "git status"), shell("s4", "git log")], "stop", "explore"),
  assistant("a3", [shell("s5", "bun test"), shell("s6", "bun run lint")], "stop", "plan"),
  user("u2", "second pass", 3),
  // Two runs: a text part separates them.
  assistant("b1", [shell("t1", "bun typecheck"), shell("t2", "bun test"), shell("t3", "bun run lint")], "stop"),
  assistant("b2", [
    { type: "text", text: "Checks pass." },
    shell("t4", "git diff"),
    shell("t5", "git status"),
    shell("t6", "git log"),
    shell("t7", "git show"),
  ], "stop"),
]

async function render(config: Config.Info) {
  await using app = await createAppFixture({
    width: 100,
    height: 40,
    config,
    args: { sessionID: session.id },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [session.id]: {} } })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/message`) return json({ data: messages.toReversed(), cursor: {} })
      if (url.pathname === `/api/session/${session.id}/inbox` || url.pathname === `/api/session/${session.id}/permission`)
        return json({ data: [] })
    },
  })
  await app.ready
  const frame = await app.waitForFrame((frame) => frame.includes("ctrl+c interrupt") && frame.includes("Checks pass."))
  console.log(`--- tool runs\n${frame}`)
  return frame
}

test("a tool run stays one summary row and one footer, split by visible content", async () => {
  const frame = await render({ animations: false, tabs: { enabled: false } })

  // Six shell calls across three steps read as one run, not three "2 commands" rows.
  expect(frame).toContain("6 commands")
  expect(frame).not.toContain("2 commands")
  // The run keeps its last footer only: earlier steps show no line of their own.
  expect(frame).toContain("Plan · fixture/fixture")
  expect(frame).not.toContain("Explore ·")
  // A text part separates the second turn's two runs.
  expect(frame).toContain("3 commands")
  expect(frame).toContain("4 commands")
  expect(frame).not.toContain("7 commands")
}, 60_000)

test("shown reasoning ends the run it follows", async () => {
  const frame = await render({ animations: false, tabs: { enabled: false }, session: { thinking: "show" } })

  // The middle step's thought renders its own row, so the six shell calls split into 2 + 4.
  expect(frame).toContain("Thought: 1ms")
  expect(frame).toContain("Plan the next command")
  expect(frame).toContain("2 commands")
  expect(frame).not.toContain("6 commands")
}, 60_000)
