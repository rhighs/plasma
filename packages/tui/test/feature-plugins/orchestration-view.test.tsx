/** @jsxImportSource @opentui/solid */
import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { SessionMessageInfo, TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { setRuns, setSteps, setTasks } from "../../src/context/orchestration"
import { Progress, WorkflowPage } from "../../src/feature-plugins/orchestration/view"
import { builtinTheme } from "../../src/theme"
import { createSignal } from "solid-js"
import { markSelected } from "../fixture/selection"

const NOW = 1_000_800
const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

type Layer = { enabled?: () => boolean; commands?: { bind?: string; run: () => unknown }[] }

function context(messages: Record<string, SessionMessageInfo[]> = {}) {
  const layers: (() => Layer)[] = []
  const calls: string[] = []
  const nav: unknown[] = []
  const [family, setFamily] = createSignal(["ses_v", "ses_e3", "ses_team", "ses_wait", "ses_done"])
  const [running, setRunning] = createSignal(["ses_v", "ses_e3", "ses_team"])
  const ctx = {
    theme,
    data: {
      session: {
        family: () => family(),
        status: (id: string) => running().includes(id) ? "running" : "idle",
        get: (id: string) => ({
          id,
          agent: id === "ses_team" ? "teammate" : "explore",
          title: id === "ses_v" ? "auth refactor" : id === "ses_team" ? "Review the API" : "Explore: question 3",
        }),
        message: { list: (id: string) => messages[id] ?? [], sync: async () => {} },
      },
    },
    ui: {
      format: { path: (p: string) => p },
      router: { navigate: (to: unknown) => nav.push(to) },
      toast: { show: () => {} },
      dialog: {
        prompt: async () => "dynamic-check",
        select: async () => "project",
      },
    },
    keymap: { layer: (fn: () => Layer) => layers.push(fn) },
    client: {
      workflow: {
        pause: async () => void calls.push("pause"),
        resume: async () => void calls.push("resume"),
        retry: async () => void calls.push("retry"),
        cancel: async () => void calls.push("cancel"),
        save: async (input: { name?: string; scope?: string }) => {
          calls.push(`save:${input.name}:${input.scope}`)
          return { name: input.name, source: input.scope, path: "/tmp/saved.ts" }
        },
      },
    },
  } as unknown as Context
  const press = (key: string) => {
    for (const fn of layers.toReversed()) {
      const layer = fn()
      if (layer.enabled && !layer.enabled()) continue
      const cmd = layer.commands?.find((c) => c.bind?.split(",").includes(key))
      if (cmd) return void cmd.run()
    }
  }
  return { ctx, press, calls, nav, setFamily, setRunning }
}

const run: WorkflowRun = {
  id: "wfr_v",
  sessionID: "ses_v",
  workflow: "ultra",
  source: "builtin",
  input: "add retry to the fetcher",
  status: "running",
  time: { created: NOW - 75_000, updated: NOW },
}

let seq = 0
const step = (
  id: string,
  kind: WorkflowStep["kind"],
  title: string,
  state: WorkflowStep["state"],
  time: Partial<WorkflowStep["time"]> = {},
  extra: Partial<WorkflowStep> = {},
): WorkflowStep => ({
  runID: run.id,
  id,
  kind,
  title,
  state,
  attempt: 1,
  time: { created: ++seq, updated: seq, ...time },
  ...extra,
})

const task = (id: string, status: TaskInfo["status"], extra: Partial<TaskInfo> = {}): TaskInfo => ({
  id,
  title: id,
  parentID: "ses_v",
  status,
  dependencies: [],
  background: false,
  time: { created: 0, updated: 0 },
  ...extra,
})

function seed() {
  const explore = [0, 1, 2, 3].map((idx) =>
    step(
      `explore.${idx}`,
      "task",
      `Explore: question ${idx}`,
      idx < 3 ? "completed" : "running",
      { started: NOW - 60_000, completed: idx < 3 ? NOW - 20_000 : undefined },
      { taskID: `tsk_e${idx}` },
    ),
  )
  setSteps(run.id, [
    step("phase#1", "phase", "Plan", "completed"),
    step(
      "plan",
      "task",
      "Plan",
      "completed",
      { started: NOW - 75_000, completed: NOW - 71_000 },
      { taskID: "tsk_plan" },
    ),
    step("phase#2", "phase", "Explore", "completed"),
    ...explore,
  ])
  setTasks("ses_v", [
    task("tsk_plan", "completed", {
      agent: "planner",
      title: "Plan",
      time: { created: 0, updated: 0, started: NOW - 75_000, completed: NOW - 71_000 },
    }),
    ...[0, 1, 2].map((idx) =>
      task(`tsk_e${idx}`, "completed", {
        agent: "explore",
        title: `Explore: question ${idx}`,
        workflow: { runID: run.id, stepID: `explore.${idx}` },
        time: { created: 0, updated: 0, started: NOW - 60_000, completed: NOW - 20_000 },
      }),
    ),
    task("tsk_e3", "running", {
      agent: "explore",
      title: "Explore: question 3",
      sessionID: "ses_e3",
      workflow: { runID: run.id, stepID: "explore.3" },
      time: { created: 0, updated: 0, started: NOW - 60_000 },
    }),
  ])
  setRuns("ses_v", [run])
}

const messages: Record<string, SessionMessageInfo[]> = {
  ses_e3: [
    {
      type: "assistant",
      id: "m1",
      agent: "explore",
      model: { id: "m", providerID: "p" },
      time: { created: 0 },
      tokens: { input: 0, output: 2_000, reasoning: 100, cache: { read: 0, write: 0 } },
      content: [
        {
          type: "tool",
          id: "t1",
          name: "grep",
          state: {
            status: "completed",
            input: { pattern: "retry" },
            content: [{ type: "text", text: "" }],
            metadata: { matches: 14 },
          },
          time: { created: 1, completed: 2 },
        },
        {
          type: "tool",
          id: "t2",
          name: "read",
          state: { status: "running", input: { path: "src/db.ts" }, metadata: {} },
          time: { created: 3 },
        },
      ],
    } as SessionMessageInfo,
  ],
}

const realNow = Date.now
afterEach(() => {
  Date.now = realNow
})

test("inline progress shows the pipeline and only running child sessions at 44/80/120 columns", async () => {
  Date.now = () => NOW
  seed()
  const { ctx } = context(messages)
  for (const width of [44, 80, 120]) {
    const app = await testRender(
      () => <Progress context={ctx} sessionID="ses_v" current="ses_v" style="bar" animate={false} />,
      {
        width,
        height: 8,
      },
    )
    try {
      await app.renderOnce()
      const frame = app.captureCharFrame()
      console.log(`--- progress @${width}\n${frame}`)
      expect(frame).toContain("agents")
      expect(frame).toContain("› explore: Explore")
      expect(frame).not.toContain("ses_wait")
      expect(frame).not.toContain("ses_done")
      expect(frame).not.toContain("○ 4 idle")
      if (width === 44) expect(frame).toContain("+1")
      else expect(frame).toContain("teammate: Review the API")
      if (width > 44) expect(frame).toContain("ultra · ✓ plan ─▶ ◐ explore ×4")
    } finally {
      app.renderer.destroy()
    }
  }
})

test("focused running agent selection survives other children disappearing, then blurs on empty", async () => {
  Date.now = () => NOW
  setRuns("ses_v", [])
  const { ctx, press, nav, setRunning, setFamily } = context()
  const [focused, setFocused] = createSignal(false)
  const app = await testRender(
    () => (
      <Progress
        context={ctx}
        sessionID="ses_v"
        current="ses_v"
        style="bar"
        animate={false}
        focused={focused()}
        onBlur={() => setFocused(false)}
      />
    ),
    {
      width: 44,
      height: 6,
    },
  )
  try {
    await app.renderOnce()
    press("right")
    expect(nav).toEqual([])
    setFocused(true)
    press("right")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("▸ teammate:")
    setRunning(["ses_team"])
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("▸ teammate:")
    press("return")
    expect(nav).toEqual([{ type: "session", sessionID: "ses_team" }])
    setFocused(true)
    setRunning(["ses_e3"])
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("▸ explore:")
    press("return")
    expect(nav).toEqual([
      { type: "session", sessionID: "ses_team" },
      { type: "session", sessionID: "ses_e3" },
    ])
    setFamily(["ses_v", "ses_done"])
    await app.renderOnce()
    expect(focused()).toBe(false)
    expect(app.captureCharFrame()).not.toContain("agents")
  } finally {
    app.renderer.destroy()
  }
})

test("agent row uses its rendered pane width and scrolls selection into view", async () => {
  setRuns("ses_v", [])
  const { ctx, press } = context()
  const [focused, setFocused] = createSignal(true)
  const app = await testRender(
    () => (
      <box width={44}>
        <Progress
          context={ctx}
          sessionID="ses_v"
          current="ses_v"
          style="bar"
          animate={false}
          focused={focused()}
          onBlur={() => setFocused(false)}
        />
      </box>
    ),
    {
      width: 120,
      height: 6,
    },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("+1")
    expect(app.captureCharFrame()).not.toContain("teammate: Review")
    press("right")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("▸ teammate:")
    expect(app.captureCharFrame()).not.toContain("explore: Explore")
  } finally {
    app.renderer.destroy()
  }
})

test("the tree roster lists agents, nests children and opens rows from the keyboard", async () => {
  Date.now = () => NOW
  setRuns("ses_v", [])
  const { ctx, press, nav } = context()
  setTasks("ses_v", [
    task("tsk_build", "running", {
      agent: "build",
      title: "refactor jwt middleware",
      sessionID: "ses_build",
      time: { created: 0, updated: 0, started: NOW - 60_000 },
    }),
    task("tsk_probe", "running", {
      agent: "explore",
      title: "find flaky test",
      parentID: "ses_build",
      sessionID: "ses_probe",
      time: { created: 0, updated: 0, started: NOW - 30_000 },
    }),
  ])
  const app = await testRender(
    () => <Progress context={ctx} sessionID="ses_v" current="ses_v" style="tree" focused animate={false} />,
    { width: 100, height: 8 },
  )
  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    console.log(`--- tree at root\n${frame}`)
    // The session is not a row: the roster is a list of its agents, nested under each other.
    expect(frame).not.toContain("auth refactor")
    expect(frame).not.toContain("you are here")
    expect(frame).not.toContain("▍")
    expect(frame).not.toContain("agents")
    expect(frame).toContain("build")
    expect(frame).toContain("└── ◐ explore")
    expect(frame).toContain("refactor jwt middleware")
    expect(frame).not.toContain("› explore: Explore")
    press("up")
    await app.renderOnce()
    expect(app.captureCharFrame()).toMatch(/▸.*◐ build/)
    expect(app.captureCharFrame()).not.toContain("▍")
  } finally {
    app.renderer.destroy()
  }

  const child = await testRender(
    () => <Progress context={ctx} sessionID="ses_v" current="ses_probe" style="tree" focused animate={false} />,
    { width: 100, height: 8 },
  )
  try {
    await child.renderOnce()
    const frame = child.captureCharFrame()
    console.log(`--- tree inside a child\n${frame}`)
    // The roster survives inside a child session without repeating where you are.
    expect(frame).not.toContain("you are here")
    expect(frame).not.toContain("▍")
    expect(frame).toContain("└── ◐ explore")
    expect(frame).toContain("↑↓ move · ⏎ open · ← parent session · esc back")
    child.renderOnce()
    press("down")
    await child.renderOnce()
    press("return")
    expect(nav).toEqual([{ type: "session", sessionID: "ses_probe" }])
    press("left")
    expect(nav).toEqual([
      { type: "session", sessionID: "ses_probe" },
      { type: "session", sessionID: "ses_build" },
    ])
  } finally {
    child.renderer.destroy()
  }
})

test("the tabs roster numbers running agents and marks the one on screen", async () => {
  Date.now = () => NOW
  setRuns("ses_v", [])
  setTasks("ses_v", [])
  const { ctx } = context()
  const app = await testRender(
    () => <Progress context={ctx} sessionID="ses_v" current="ses_team" style="tabs" animate={false} />,
    { width: 120, height: 6 },
  )
  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    console.log(`--- tabs\n${frame}`)
    expect(frame).toContain("1 › explore: Explore")
    expect(frame).toContain("2 ● teammate: Review the API")
    expect(frame).not.toContain("○ 4 idle")
  } finally {
    app.renderer.destroy()
  }
})

test("the palette style keeps the roster out of the way", async () => {
  Date.now = () => NOW
  seed()
  const { ctx } = context(messages)
  const app = await testRender(
    () => <Progress context={ctx} sessionID="ses_v" current="ses_v" style="palette" focused animate={false} />,
    { width: 100, height: 8 },
  )
  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    console.log(`--- palette\n${frame}`)
    expect(frame).not.toContain("agents")
    expect(frame).not.toContain("↑↓ move")
    expect(frame).toContain("ultra · ✓ plan ─▶ ◐ explore ×4")
  } finally {
    app.renderer.destroy()
  }
})

test("the wide workflow page lists phases and agents and opens an agent session", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, press, nav } = context(messages)
  const app = await testRender(() => <WorkflowPage context={ctx} sessionID="ses_v" onBack={() => {}} />, {
    width: 120,
    height: 24,
  })
  try {
    await app.renderOnce()
    const frame = markSelected(app.captureSpans())
    console.log(`--- workflow wide\n${frame}`)
    expect(frame).toContain("phases")
    expect(frame).toMatch(/1 plan/)
    expect(frame).toMatch(/2 explore/)
    expect(frame).toContain("explore · 4 agents")
    expect(frame).toContain("Explore: question 3")
    expect(frame).toMatch(/explore · 2\.1k · 1m/)

    press("down")
    press("down")
    press("down")
    await app.renderOnce()
    const agent = markSelected(app.captureSpans())
    console.log(`--- workflow wide agent\n${agent}`)
    expect(agent).toMatch(/▸ ◐ Explore: question 3/)
    expect(agent).toContain('• Searched "retry" · 14 hits')
    expect(agent).toContain("◐ reading src/db.ts")
    press("return")
    expect(nav).toEqual([{ type: "session", sessionID: "ses_e3" }])
  } finally {
    app.renderer.destroy()
  }
})

test("the narrow workflow page moves between stages, drills in and drives the run", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, press, calls } = context(messages)
  let back = 0
  const app = await testRender(() => <WorkflowPage context={ctx} sessionID="ses_v" onBack={() => back++} />, {
    width: 80,
    height: 24,
  })
  try {
    await app.renderOnce()
    const graph = markSelected(app.captureSpans())
    console.log(`--- workflow narrow\n${graph}`)
    expect(graph).toMatch(/▸ ◐ explore ×4\s+3\/4 1m/)
    expect(graph).toMatch(/ {2}✓ plan\s+4s/)
    expect(graph).toContain("explore ×4 · running · 3/4 · 1m")
    expect(graph).not.toContain("Explore: question 3")

    press("return")
    await app.renderOnce()
    const drilled = markSelected(app.captureSpans())
    console.log(`--- workflow narrow drilled\n${drilled}`)
    expect(drilled).toContain("▸ ✓ Explore: question 0")
    press("down")
    press("down")
    press("down")
    await app.renderOnce()
    const agent = markSelected(app.captureSpans())
    console.log(`--- workflow narrow agent\n${agent}`)
    expect(agent).toMatch(/▸ ◐ Explore: question 3\s+explore · 1m · 2\.1k/)
    expect(agent).toContain('• Searched "retry" · 14 hits')
    expect(agent).toContain("◐ reading src/db.ts")

    press("escape")
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain('Searched "retry"')
    press("left")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("plan · done · 4s")
    press("escape")
    press("p")
    press("x")
    press("r")
  } finally {
    app.renderer.destroy()
  }
  expect(back).toBe(1)
  expect(calls).toEqual(["pause", "cancel", "retry"])
})

test("the workflow page saves a run that has a script", async () => {
  Date.now = () => NOW
  setSteps("wfr_dyn", [])
  setTasks("ses_v", [])
  setRuns("ses_v", [
    {
      ...run,
      id: "wfr_dyn",
      workflow: "dynamic-check",
      source: "dynamic",
      path: "/tmp/dynamic-check.ts",
      status: "completed",
      time: { created: NOW - 5_000, updated: NOW, completed: NOW },
    },
  ])
  const { ctx, press, calls } = context()
  const app = await testRender(() => <WorkflowPage context={ctx} sessionID="ses_v" onBack={() => {}} />, {
    width: 120,
    height: 20,
  })
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("s save")
    press("s")
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(calls).toContain("save:dynamic-check:project")
  } finally {
    app.renderer.destroy()
  }
})
