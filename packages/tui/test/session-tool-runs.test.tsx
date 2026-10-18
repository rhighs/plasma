import { expect, test } from "bun:test"
import type { SessionMessageAssistant, SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import type { Config } from "../src/config"
import { append, type SessionRow } from "../src/routes/session/grouping/session"
import { reduceSessionRows } from "../src/routes/session/rows"
import { contentRow, createAppFixture, terminalFor } from "./fixture/app"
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

const read = (id: string, path: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "read",
  state: { status: "completed", input: { path }, content: [{ type: "text", text: "" }], metadata: {} },
  time: done,
})

const edit = (id: string, path: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "edit",
  state: { status: "completed", input: { path }, content: [{ type: "text", text: "" }], metadata: {} },
  time: done,
})

const write = (id: string, path: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "write",
  state: { status: "completed", input: { path }, content: [{ type: "text", text: "" }], metadata: {} },
  time: done,
})

/** A background-shell completion notice, projected into history as a synthetic message. */
const shellNotice = (id: string, command: string, shellID: string): SessionMessageInfo => ({
  type: "synthetic",
  id,
  text: "Shell finished",
  description: command,
  metadata: { source: "shell", shellID, jobID: shellID, state: "completed" },
  time: { created: 3 },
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

/** A turn ended; with markers in history the projection stops calling the session legacy. */
const idle = (id: string, created: number): SessionMessageInfo => ({
  type: "idle",
  id,
  outcome: "succeeded",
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
// run leaves no footer behind: a clean finish renders nothing after its last row.
test("tool parts across assistant messages join one run and leave no footer", () => {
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
    { type: "part", ref: { messageID: "a2", partID: "text:0" } },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 1,
      children: [partChild("a2", "s3")],
    },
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
  ])
  expect(reduceSessionRows(messages, new Set(), false, "medium", "shown").map((row) => row.type)).toEqual([
    "message",
    "group",
    "group",
    "group",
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
  assistant(
    "a2",
    [thought("Plan the next command"), shell("s3", "git status"), shell("s4", "git log")],
    "stop",
    "explore",
  ),
  assistant("a3", [shell("s5", "bun test"), shell("s6", "bun run lint")], "stop", "plan"),
  user("u2", "second pass", 3),
  // Two runs: a text part separates them.
  assistant("b1", [shell("t1", "bun typecheck"), shell("t2", "bun test"), shell("t3", "bun run lint")], "stop"),
  assistant(
    "b2",
    [
      { type: "text", text: "Checks pass." },
      shell("t4", "git diff"),
      shell("t5", "git status"),
      shell("t6", "git log"),
      shell("t7", "git show"),
    ],
    "stop",
  ),
]

const subagent = (id: string, agent: string, description: string): SessionMessageAssistantTool => ({
  type: "tool",
  id,
  name: "subagent",
  state: {
    status: "completed",
    input: { agent, description },
    content: [{ type: "text", text: "" }],
    metadata: {},
  },
  time: done,
})

/** A running child session; the roster shows it even before any task row for it exists. */
const childSession = (id: string, agent: string, title: string) => ({
  id,
  title,
  agent,
  parentID: session.id,
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
})

async function render(
  config: Config.Info,
  options: {
    history?: SessionMessageInfo[]
    children?: ReturnType<typeof childSession>[]
    ready?: (frame: string) => boolean
    width?: number
  } = {},
) {
  const history = options.history ?? messages
  const children = options.children ?? []
  await using app = await createAppFixture({
    width: terminalFor(options.width ?? 100),
    height: 40,
    config,
    args: { sessionID: session.id },
    fetch: (url) => {
      if (url.pathname === "/api/session")
        return url.searchParams.get("parentID") === session.id
          ? json({ data: children, cursor: {} })
          : json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active")
        return json({ data: Object.fromEntries([session, ...children].map((item) => [item.id, {}])) })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/message`) return json({ data: history.toReversed(), cursor: {} })
      if (
        url.pathname === `/api/session/${session.id}/inbox` ||
        url.pathname === `/api/session/${session.id}/permission`
      )
        return json({ data: [] })
      if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
        return json({ data: [], cursor: {} })
    },
  })
  await app.ready
  const ready =
    options.ready ?? ((frame: string) => frame.includes("ctrl+c interrupt") && frame.includes("Checks pass."))
  const frame = await app.waitForFrame(ready)
  console.log(`--- tool runs\n${frame}`)
  return frame
}

test("a tool run stays one summary row and no footer, split by visible content", async () => {
  const frame = await render({ animations: false, tabs: { enabled: false } })

  // Six shell calls across three steps read as one run, not three "2 commands" rows.
  expect(frame).toContain("6 commands")
  expect(frame).not.toContain("2 commands")
  // No finished run leaves a line of its own: the prompt status line already carries the model.
  expect(frame).not.toContain("Plan · fixture/fixture")
  expect(frame).not.toContain("Explore ·")
  expect(frame).not.toContain("fixture/fixture")
  // A text part separates the second turn's two runs.
  expect(frame).toContain("3 commands")
  expect(frame).toContain("4 commands")
  expect(frame).not.toContain("7 commands")
}, 60_000)

// The removed footer painted agent, model, turn duration and tok/s at every width it fit. A clean
// turn must now end on its last real row at both narrow and wide terminals.
test("a finished turn renders no footer line at 80 and 120 columns", async () => {
  for (const width of [80, 120]) {
    const frame = await render(
      { animations: false, tabs: { enabled: false } },
      { width, ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("Checks pass.") },
    )
    expect(frame).not.toContain("fixture/fixture")
    expect(frame).not.toContain(" tok/s")
    expect(frame).not.toContain("Plan ·")
  }
}, 60_000)

test("shown reasoning ends the run it follows", async () => {
  const frame = await render({ animations: false, tabs: { enabled: false }, session: { thinking: "show" } })

  // The middle step's thought renders its own row, so the six shell calls split into 2 + 4.
  expect(frame).toContain("Thought: 1ms")
  expect(frame).toContain("Plan the next command")
  expect(frame).toContain("2 commands")
  expect(frame).not.toContain("6 commands")
}, 60_000)

// One run of delegations reads as its count; the roster tree is the place that names each agent.
test("a run of delegations collapses into one count row while the tree keeps the names", async () => {
  const reviewers = [
    { session: "ses_rv_coherence", agent: "ce-coherence-reviewer", title: "Coherence review of plan" },
    { session: "ses_rv_gaps", agent: "ce-gap-finder", title: "Find gaps in the plan" },
    { session: "ses_rv_adversarial", agent: "ce-adversarial", title: "Challenge the plan" },
  ]
  const history: SessionMessageInfo[] = [
    user("u1", "Review the plan", 0),
    ...reviewers.map((item, index) =>
      assistant(`d${index + 1}`, [subagent(`d${index + 1}`, item.agent, item.title)], "stop"),
    ),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      children: reviewers.map((item) => childSession(item.session, item.agent, item.title)),
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("3 delegations"),
    },
  )

  // Three delegations with nothing between them are one row, counted, not one row per agent.
  expect(frame).toContain("3 delegations")
  expect(frame).not.toContain("Subagent —")
  for (const item of reviewers) {
    // The roster lists every agent once and is the only place its name appears.
    expect(frame.split(item.agent).length - 1).toBe(1)
  }
}, 60_000)

// Losing the roster must not cost the single delegation's agent name.
test("a single delegation still names its agent when the roster is off", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Review the plan", 0),
    assistant("d1", [subagent("d1", "ce-coherence-reviewer", "Coherence review of plan")], "stop"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false }, session: { agents: "palette" } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("Coherence-Reviewer Subagent"),
    },
  )
  expect(frame).toContain("Coherence-Reviewer Subagent — Coherence review of plan")
  expect(frame).not.toContain("1 delegation")
}, 60_000)

// The user's frame stacked "2 commands" / "2 edits" / "2 tools · 1 command, 1 write" /
// "2 tools · 1 read, 1 command" with nothing between them. Runs with nothing visible
// between them are one run, so the frame holds one counted row and no per-step rows.
test("consecutive small tool runs render one summary row, not one row per step", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Do the work", 0),
    assistant("m1", [shell("m1a", "ls"), shell("m1b", "pwd")], "stop"),
    assistant("m2", [edit("m2a", "a.ts"), edit("m2b", "b.ts")], "stop"),
    assistant("m3", [shell("m3a", "sed -n 1,2p engine.ts"), write("m3a2", "notes.md")], "stop"),
    assistant("m4", [read("m4a", "engine.ts"), shell("m4b", "grep -n draw engine.ts")], "stop"),
    assistant("m5", [read("m5a", "engine.ts"), read("m5b", "engine.ts")], "stop"),
    assistant("m6", [read("m6a", "engine.ts")], "stop"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("11 tools ·"),
    },
  )

  // All eleven tools read as one run: one row, counted once, in one format.
  const lines = frame.split("\n").map((line) => contentRow(line).trim())
  expect(lines.filter((line) => /^\d+ tools · /.test(line))).toEqual([
    "11 tools · 4 reads, 4 commands, 2 edits, 1 write",
  ])
  // Not the frame's four small runs, and not the single-tool format either.
  expect(lines.filter((line) => /^\d+ (commands?|edits?|writes?|reads?)$/.test(line))).toEqual([])
}, 60_000)

// The user's frame, step for step: four tool-only steps with nothing visible between them read
// as one run in one row, not as "2 commands" over "2 edits" over two mixed rows. The idle marker
// and next turn behind them make the history a real session's, not a legacy one.
test("the frame's four stacked summaries merge into one counted row", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Do the work", 0),
    assistant("m1", [shell("m1a", "ls"), shell("m1b", "pwd")], "stop"),
    assistant("m2", [edit("m2a", "a.ts"), edit("m2b", "b.ts")], "stop"),
    assistant("m3", [shell("m3a", "sed -n 1,2p engine.ts"), write("m3a2", "notes.md")], "stop"),
    assistant("m4", [read("m4a", "engine.ts"), shell("m4b", "grep -n draw engine.ts")], "stop"),
    idle("i1", 3),
    user("u2", "Again", 4),
    assistant("m5", [shell("m5a", "bun test")], "stop"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("8 tools ·"),
    },
  )

  const lines = frame.split("\n").map((line) => contentRow(line).trim())
  expect(lines.filter((line) => /^\d+ tools · /.test(line))).toEqual(["8 tools · 4 commands, 2 edits, 1 read, 1 write"])
  // None of the four stacked rows survives: not a single-kind count, not a per-step mixed count.
  expect(lines.filter((line) => /^\d+ (commands?|edits?|writes?|reads?)$/.test(line))).toEqual([])
  expect(frame).not.toContain("2 tools · 1 command, 1 write")
  expect(frame).not.toContain("2 tools · 1 read, 1 command")
  // The next turn stays its own run: one command in its own block, not a ninth tool above.
  expect(frame).toContain("bun test")
  expect(frame).toContain("exit 0 · 0s")
}, 60_000)

// The same file read three times inside one run is the run's summary, not three rows
// under it: the row the user reads and the count it shows must describe the same set.
test("a repeated read inside one run renders once, under a summary that counts it", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Inspect the engine", 0),
    assistant("m1", [read("m1a", "engine.ts"), shell("m1b", "grep -n draw engine.ts")], "stop"),
    assistant("m2", [read("m2a", "engine.ts"), read("m2b", "engine.ts")], "stop"),
    assistant("m3", [read("m3a", "engine.ts")], "stop"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("5 tools ·"),
    },
  )

  expect(frame).toContain("5 tools · 4 reads, 1 command")
  // The reads belong to the run above; they do not also render as rows of their own.
  expect(frame).not.toContain("Read engine.ts")
}, 60_000)

// The summary the user reads is computed from the run's children, so the two can never
// disagree: one group holds exactly the five parts, four reads of engine.ts and one command.
test("a run's children and its counted summary hold the same repeated reads", () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Inspect the engine", 0),
    assistant("m1", [read("m1a", "engine.ts"), shell("m1b", "grep -n draw engine.ts")], "stop"),
    assistant("m2", [read("m2a", "engine.ts"), read("m2b", "engine.ts")], "stop"),
    assistant("m3", [read("m3a", "engine.ts")], "stop"),
  ]

  expect(reduceSessionRows(history)).toEqual([
    { type: "message", messageID: "u1" },
    {
      type: "group",
      kind: "tools",
      pending: [],
      completed: true,
      size: 5,
      children: [
        partChild("m1", "m1a"),
        partChild("m1", "m1b"),
        partChild("m2", "m2a"),
        partChild("m2", "m2b"),
        partChild("m3", "m3a"),
      ],
    },
  ])
})

// A run of reads alone keeps the detailed exploration label, which names the file once however
// many times the run read it: the same-file reads render once, not one row per read.
test("three reads of the same file in one run render one row", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Inspect the engine", 0),
    assistant("m1", [read("m1a", "engine.ts")], "stop"),
    assistant("m2", [read("m2a", "engine.ts")], "stop"),
    assistant("m3", [read("m3a", "engine.ts")], "stop"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("Read engine.ts"),
    },
  )

  const lines = frame.split("\n").map((line) => contentRow(line).trim())
  expect(lines.filter((line) => line.startsWith("Read engine.ts"))).toEqual(["Read engine.ts"])
  expect(lines.filter((line) => /^\d+ (reads?|tools · )/.test(line))).toEqual([])
}, 60_000)

// A background shell's completion notice lands in history between whatever the agent was
// doing by then — an exit block, a read row — and is a top-level row, not a child of either.
test("a shell completion notice keeps the gutter, not a fake nesting", async () => {
  const history: SessionMessageInfo[] = [
    user("u1", "Build and inspect", 0),
    assistant("m1", [shell("m1a", "cd apps/ui && pnpm build")], "stop"),
    shellNotice("n1", "cd apps/ui && pnpm build 2>&1 | tail -12", "sh_1"),
    assistant("m2", [{ type: "text", text: "Build is in." }, read("m2a", "engine.ts")], "stop"),
    shellNotice("n2", "cd apps/ui/src && node shots.mjs http://127.0.0.1:5273", "sh_2"),
  ]
  const frame = await render(
    { animations: false, tabs: { enabled: false } },
    {
      history,
      ready: (frame) => frame.includes("ctrl+c interrupt") && frame.includes("127.0.0.1:5273"),
    },
  )

  const lines = frame.split("\n")
  const notices = lines.map((line, index) => ({ line, index })).filter(({ line }) => line.includes("↳ Shell finished"))
  const indent = (line: string) => contentRow(line).length - contentRow(line).trimStart().length
  const exitAt = lines.findIndex((line) => line.includes("exit 0 · 0s"))
  const readAt = lines.findIndex((line) => line.includes("Read engine.ts"))
  expect(notices).toHaveLength(2)
  // History puts the first notice after the exit block and the second after the read row.
  expect(exitAt).toBeGreaterThan(-1)
  expect(readAt).toBeGreaterThan(exitAt)
  expect(notices[0]!.index).toBeGreaterThan(exitAt)
  expect(notices[1]!.index).toBeGreaterThan(readAt)
  for (const { line } of notices) {
    // The notice starts in the same column as a plain transcript row, not inside the row above it.
    expect(contentRow(line).trimStart().startsWith("↳ Shell finished")).toBe(true)
    expect(indent(line)).toBe(indent(lines[readAt]!))
  }
}, 60_000)

// The chosen reading for completion notices: a top-level transcript row. A live notice arrives
// while a run is streaming; it owns its line at the transcript gutter, splits the run it lands
// in, and does not hide inside the run above however the shell metadata matches.
test("a live shell completion notice is a top-level row between run rows", async () => {
  const sessionID = "ses_live_notice"
  const session = {
    id: sessionID,
    title: "Live notice",
    projectID: "proj_test",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const history = [user("u0", "Do the work", 0)]
  await using app = await createAppFixture({
    width: terminalFor(100),
    height: 40,
    config: { animations: false, tabs: { enabled: false } },
    args: { sessionID },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [sessionID]: {} } })
      if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
      if (url.pathname === `/api/session/${sessionID}/message`) return json({ data: history.toReversed(), cursor: {} })
      if (url.pathname === `/api/session/${sessionID}/inbox` || url.pathname === `/api/session/${sessionID}/permission`)
        return json({ data: [] })
      return undefined
    },
  })
  await app.ready
  await app.waitForFrame((frame) => frame.includes("Do the work"))
  let at = 0
  const step = (
    messageID: string,
    tools: readonly [string, string, Record<string, unknown>][],
    finish: "stop" | "tool-calls",
  ) => {
    app.events.emit({
      id: `evt_${messageID}_started`,
      created: ++at,
      type: "session.step.started",
      durable: { aggregateID: sessionID, seq: at, version: 1 },
      location: { directory },
      data: { sessionID, assistantMessageID: messageID, agent: "build", model, started: at },
    })
    for (const [id, name, input] of tools) {
      app.events.emit({
        id: `evt_${id}_started`,
        created: ++at,
        type: "session.tool.input.started",
        durable: { aggregateID: sessionID, seq: at, version: 1 },
        location: { directory },
        data: { sessionID, assistantMessageID: messageID, id, name },
      })
      app.events.emit({
        id: `evt_${id}_called`,
        created: ++at,
        type: "session.tool.called",
        durable: { aggregateID: sessionID, seq: at, version: 1 },
        location: { directory },
        data: { sessionID, assistantMessageID: messageID, id, input, executed: true },
      })
      app.events.emit({
        id: `evt_${id}_success`,
        created: ++at,
        type: "session.tool.success",
        durable: { aggregateID: sessionID, seq: at, version: 2 },
        location: { directory },
        data: {
          sessionID,
          assistantMessageID: messageID,
          id,
          content: [{ type: "text", text: "" }],
          metadata: input.background === true ? { shellID: id } : {},
          executed: true,
        },
      })
    }
    app.events.emit({
      id: `evt_${messageID}_ended`,
      created: ++at,
      type: "session.step.ended",
      durable: { aggregateID: sessionID, seq: at, version: 1 },
      location: { directory },
      data: {
        sessionID,
        assistantMessageID: messageID,
        finish,
        cost: 0,
        tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      },
    })
  }

  step("l1", [["l1", "shell", { command: "cd apps/ui && pnpm build", background: true }]], "tool-calls")
  step(
    "l2",
    [
      ["l2", "read", { path: "engine.ts" }],
      ["l3", "shell", { command: "grep -n draw engine.ts" }],
    ],
    "tool-calls",
  )
  await app.waitForFrame((frame) => frame.includes("3 tools · 2 commands, 1 read"), { maxPasses: 200 })
  // The notice belongs to the background shell l1 above, but it is an event of its own: the row
  // is top-level, so it starts at the gutter and visibly splits the run it lands in.
  app.events.emit({
    id: "evt_notice_1",
    created: ++at,
    type: "session.synthetic",
    durable: { aggregateID: sessionID, seq: at, version: 1 },
    location: { directory },
    data: {
      sessionID,
      text: '<shell id="job_1" state="completed" command="cd apps/ui && pnpm build">\nbuild done\n</shell>',
      description: "cd apps/ui && pnpm build 2>&1 | tail -12",
      metadata: { source: "shell", shellID: "l1", jobID: "job_1", state: "completed" },
    },
  })
  step(
    "l4",
    [
      ["l4", "read", { path: "engine.ts" }],
      ["l5", "read", { path: "engine.ts" }],
      ["l6", "write", { path: "notes.md" }],
    ],
    "stop",
  )

  const frame = await app.waitForFrame(
    (frame) => frame.includes("ctrl+c interrupt") && frame.includes("3 tools · 2 reads, 1 write"),
    { maxPasses: 200 },
  )
  const lines = frame.split("\n")
  const indent = (line: string) => contentRow(line).length - contentRow(line).trimStart().length
  const noticeAt = lines.findIndex((line) => line.includes("↳ Shell finished"))
  const beforeAt = lines.findIndex((line) => line.includes("3 tools · 2 commands, 1 read"))
  const afterAt = lines.findIndex((line) => line.includes("3 tools · 2 reads, 1 write"))
  expect(noticeAt).toBeGreaterThan(-1)
  expect(beforeAt).toBeGreaterThan(-1)
  expect(afterAt).toBeGreaterThan(noticeAt)
  expect(noticeAt).toBeGreaterThan(beforeAt)
  // One notice, alone on its line, in the same column as the run rows around it.
  expect(lines.filter((line) => line.includes("↳ Shell finished"))).toHaveLength(1)
  expect(indent(lines[noticeAt]!)).toBe(indent(lines[beforeAt]!))
  expect(indent(lines[noticeAt]!)).toBe(indent(lines[afterAt]!))
  expect(contentRow(lines[noticeAt]!).trimStart().startsWith("↳ Shell finished · cd apps/ui && pnpm build")).toBe(true)
}, 60_000)

// The frame's shape streamed the way a live turn arrives: each step opens and its tools
// start and finish one at a time. The live path must collapse the same way history does.
test("live tool steps with nothing between them stay one run row", async () => {
  const sessionID = "ses_live_runs"
  const session = {
    id: sessionID,
    title: "Live runs",
    projectID: "proj_test",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const history = [user("u0", "Do the work", 0)]
  await using app = await createAppFixture({
    width: terminalFor(100),
    height: 40,
    config: { animations: false, tabs: { enabled: false } },
    args: { sessionID },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === "/api/session/active") return json({ data: { [sessionID]: {} } })
      if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
      if (url.pathname === `/api/session/${sessionID}/message`) return json({ data: history.toReversed(), cursor: {} })
      if (url.pathname === `/api/session/${sessionID}/inbox` || url.pathname === `/api/session/${sessionID}/permission`)
        return json({ data: [] })
      return undefined
    },
  })
  await app.ready
  // The initial message sync replaces the store; wait for it to land before the live turn.
  await app.waitForFrame((frame) => frame.includes("Do the work"))
  let at = 0
  const step = (
    messageID: string,
    tools: readonly [string, string, Record<string, unknown>][],
    finish: "stop" | "tool-calls",
  ) => {
    app.events.emit({
      id: `evt_${messageID}_started`,
      created: ++at,
      type: "session.step.started",
      durable: { aggregateID: sessionID, seq: at, version: 1 },
      location: { directory },
      data: { sessionID, assistantMessageID: messageID, agent: "build", model, started: at },
    })
    for (const [id, name, input] of tools) {
      app.events.emit({
        id: `evt_${id}_started`,
        created: ++at,
        type: "session.tool.input.started",
        durable: { aggregateID: sessionID, seq: at, version: 1 },
        location: { directory },
        data: { sessionID, assistantMessageID: messageID, id, name },
      })
      app.events.emit({
        id: `evt_${id}_called`,
        created: ++at,
        type: "session.tool.called",
        durable: { aggregateID: sessionID, seq: at, version: 1 },
        location: { directory },
        data: { sessionID, assistantMessageID: messageID, id, input, executed: true },
      })
      app.events.emit({
        id: `evt_${id}_success`,
        created: ++at,
        type: "session.tool.success",
        durable: { aggregateID: sessionID, seq: at, version: 2 },
        location: { directory },
        data: {
          sessionID,
          assistantMessageID: messageID,
          id,
          content: [{ type: "text", text: "" }],
          metadata: {},
          executed: true,
        },
      })
    }
    app.events.emit({
      id: `evt_${messageID}_ended`,
      created: ++at,
      type: "session.step.ended",
      durable: { aggregateID: sessionID, seq: at, version: 1 },
      location: { directory },
      data: {
        sessionID,
        assistantMessageID: messageID,
        finish,
        cost: 0,
        tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      },
    })
  }

  const summaries = (frame: string) =>
    frame
      .split("\n")
      .map((line) => contentRow(line).trim())
      .filter((line) => /^\d+ (tools · |[a-z]+s?$)/.test(line))

  step(
    "live1",
    [
      ["l1", "shell", { command: "ls" }],
      ["l2", "shell", { command: "pwd" }],
    ],
    "tool-calls",
  )
  await app.waitForFrame((frame) => frame.includes("2 commands"), { maxPasses: 200 })

  step(
    "live2",
    [
      ["l3", "edit", { path: "a.ts" }],
      ["l4", "edit", { path: "b.ts" }],
    ],
    "tool-calls",
  )
  // The label follows the run's contents: the same row is recalculated, and the stale
  // single-kind "2 commands" row does not survive next to the mixed tools.
  const merged = await app.waitForFrame((frame) => frame.includes("4 tools ·"), { maxPasses: 200 })
  expect(summaries(merged)).toEqual(["4 tools · 2 edits, 2 commands"])

  step(
    "live3",
    [
      ["l5", "shell", { command: "sed -n 1,2p engine.ts" }],
      ["l6", "write", { path: "notes.md" }],
    ],
    "tool-calls",
  )
  step(
    "live4",
    [
      ["l7", "read", { path: "engine.ts" }],
      ["l8", "shell", { command: "grep -n draw engine.ts" }],
      ["l9", "read", { path: "engine.ts" }],
    ],
    "stop",
  )

  const frame = await app.waitForFrame((frame) => frame.includes("ctrl+c interrupt") && frame.includes("9 tools ·"), {
    maxPasses: 200,
  })
  expect(summaries(frame)).toEqual(["9 tools · 4 commands, 2 edits, 2 reads, 1 write"])
  // The second read of the same file joined the run instead of rendering a row of its own.
  expect(frame).not.toContain("Read engine.ts")
}, 60_000)
