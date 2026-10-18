/** @jsxImportSource @opentui/solid */
import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { TaskInfo, WorkflowDefinition, WorkflowRun, WorkflowStep } from "@supercode/client"
import type { ConnectionStatus, Context, PanelInput, Route } from "@supercode/plugin/tui/context"
import type { JSX } from "@opentui/solid"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { createSignal } from "solid-js"
import { createStore, produce } from "solid-js/store"
import { setRuns, setSteps, setTasks } from "../../src/context/orchestration"
import { ConfigProvider } from "../../src/config"
import orchestration from "../../src/feature-plugins/orchestration/index"
import { closeWorkflowPanel, WorkflowPanel, WorkflowPanelControl } from "../../src/feature-plugins/orchestration/panel"
import { builtinTheme } from "../../src/theme"
import { markSelected } from "../fixture/selection"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const NOW = 1_000_800
const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

type Layer = {
  enabled?: () => boolean
  commands?: { id?: string; bind?: string; enabled?: boolean | (() => boolean); run: (input?: string) => unknown }[]
}

type Claim = { target: string; render: (input: never) => JSX.Element }

function context(options: { connection?: () => ConnectionStatus; route?: () => Route } = {}) {
  const layers: (() => Layer)[] = []
  const nav: unknown[] = []
  const toasts: string[] = []
  const dispatched: string[] = []
  const opened: string[] = []
  const closed: number[] = []
  const claims: Claim[] = []
  const saves: unknown[] = []
  const shown: (() => JSX.Element)[] = []
  const [panel, setPanel] = createSignal<{ name: string; sessionID: string }>()
  const stores = new Map<
    string,
    readonly [unknown, (mutation: (draft: Record<string, unknown>) => void) => Promise<void>]
  >()
  const store = (key: string, input: { initial: Record<string, unknown> }) => {
    const found = stores.get(key)
    if (found) return found
    const [value, setValue] = createStore(input.initial)
    const entry = [
      value,
      async (mutation: (draft: Record<string, unknown>) => void) => {
        setValue(produce(mutation))
      },
    ] as const
    stores.set(key, entry)
    return entry
  }
  const ctx = {
    theme,
    connection: { status: () => options.connection?.() ?? "connected" },
    data: {
      session: { root: (id: string) => id, status: () => "idle" },
      on: () => () => {},
    },
    storage: { store, memory: store },
    ui: {
      format: { path: (value: string) => value },
      router: {
        current: () => options.route?.() ?? { type: "session", sessionID: "ses_v" },
        navigate: (to: unknown) => nav.push(to),
        register: () => () => {},
      },
      toast: { show: (input: { message: string }) => toasts.push(input.message) },
      panel: {
        open: (name: string) => {
          opened.push(name)
          setPanel({ name, sessionID: "ses_v" })
          return true
        },
        close: () => {
          closed.push(closed.length + 1)
          setPanel(undefined)
        },
        current: () => panel(),
      },
      dialog: {
        show: (render: () => JSX.Element) => shown.push(render),
        clear: () => {},
        prompt: async () => "saved-name",
        select: async () => "global",
      },
      slot: (claim: unknown) => {
        const typed = claim as { append?: string; prepend?: string; render: (input: never) => JSX.Element }
        claims.push({ target: typed.append ?? typed.prepend ?? "", render: typed.render })
        return () => {}
      },
    },
    keymap: {
      layer: (fn: () => Layer) => layers.push(fn),
      dispatch: (id: string) => dispatched.push(id),
      mode: { current: () => "base", push: () => () => {} },
    },
    client: {
      task: { list: async () => [] },
      workflow: {
        list: async () => [],
        get: async () => ({ run, steps: [] }),
        definition: { list: async () => [definition] },
        recent: async () => [],
        save: async (input: unknown) => {
          saves.push(input)
          return { name: "saved-name", source: "global", path: "/tmp/saved.ts" }
        },
      },
    },
  } as unknown as Context
  const press = (key: string) => {
    for (const fn of layers.toReversed()) {
      const layer = fn()
      if (layer.enabled && !layer.enabled()) continue
      const command = layer.commands?.find((item) => item.bind?.split(",").includes(key))
      if (command) return void command.run()
    }
  }
  const command = (id: string) => {
    for (const fn of layers.toReversed()) {
      const layer = fn()
      if (layer.enabled && !layer.enabled()) continue
      const found = layer.commands?.find((item) => item.id === id)
      if (found) return found
    }
  }
  const runCommand = async (id: string) => {
    const found = command(id)
    if (found) await found.run()
  }
  return {
    ctx,
    press,
    command,
    runCommand,
    nav,
    toasts,
    dispatched,
    opened,
    closed,
    stores,
    setPanel,
    claims,
    saves,
    shown,
  }
}

function panelInput(options: { presentation?: PanelInput["presentation"]; focused?: boolean; width?: number } = {}) {
  return {
    name: "workflow",
    sessionID: "ses_v",
    width: options.width ?? 50,
    presentation: options.presentation ?? "panel",
    get focused() {
      return options.focused ?? true
    },
    focus: () => {},
    close: () => {},
    toggleFullscreen: () => {},
  } satisfies PanelInput
}

const run: WorkflowRun = {
  id: "wfr_v",
  sessionID: "ses_v",
  workflow: "ultra",
  source: "builtin",
  status: "running",
  time: { created: NOW - 90_000, updated: NOW - 2_000 },
}

const definition: WorkflowDefinition = {
  name: "ultra",
  description: "Plan, explore, implement and verify a task",
  source: "builtin",
  phases: [{ title: "Plan" }, { title: "Explore" }, { title: "Implement" }],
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
  setSteps(run.id, [
    step("phase#1", "phase", "Plan", "completed"),
    step(
      "plan",
      "task",
      "Plan the change",
      "completed",
      { started: NOW - 75_000, completed: NOW - 71_000 },
      { taskID: "tsk_plan" },
    ),
    step("phase#2", "phase", "Explore", "completed"),
    step(
      "explore.0",
      "task",
      "Explore: question 0",
      "completed",
      { started: NOW - 60_000, completed: NOW - 30_000 },
      { taskID: "tsk_e0" },
    ),
    step(
      "explore.1",
      "task",
      "Explore: question 1",
      "running",
      { started: NOW - 60_000, updated: NOW - 300_000 },
      { taskID: "tsk_e1" },
    ),
    step(
      "repair#1",
      "task",
      "Repair 1/3",
      "failed",
      { started: NOW - 50_000, completed: NOW - 40_000 },
      { taskID: "tsk_r1", attempt: 2, error: "exit 1: tests failed" },
    ),
    step("verify.0", "verify", "Verify: bun test", "waiting"),
  ])
  setTasks("ses_v", [
    task("tsk_plan", "completed", {
      agent: "planner",
      title: "Plan the change",
      workflow: { runID: run.id, stepID: "plan" },
      time: { created: 0, updated: 0, started: NOW - 75_000, completed: NOW - 71_000 },
    }),
    task("tsk_e0", "completed", {
      agent: "explore",
      title: "Explore: question 0",
      workflow: { runID: run.id, stepID: "explore.0" },
      time: { created: 0, updated: 0, started: NOW - 60_000, completed: NOW - 30_000 },
    }),
    task("tsk_e1", "running", {
      agent: "explore",
      title: "Explore: question 1",
      sessionID: "ses_e1",
      workflow: { runID: run.id, stepID: "explore.1" },
      time: { created: 0, updated: NOW - 300_000, started: NOW - 60_000 },
    }),
    task("tsk_r1", "failed", {
      agent: "general",
      title: "Repair 1/3",
      error: "exit 1: tests failed",
      workflow: { runID: run.id, stepID: "repair#1" },
      time: { created: 0, updated: NOW - 40_000, started: NOW - 50_000, completed: NOW - 40_000 },
    }),
  ])
  setRuns("ses_v", [run])
}

const realNow = Date.now
afterEach(() => {
  Date.now = realNow
})

async function renderPanel(
  ctx: Context,
  input: PanelInput = panelInput(),
  size: { width: number; height: number } = { width: 100, height: 24 },
) {
  let closes = 0
  const app = await testRender(
    () => <WorkflowPanel context={ctx} sessionID="ses_v" input={input} onClose={() => closes++} />,
    size,
  )
  await app.renderOnce()
  return { app, closes: () => closes }
}

test("the panel projects authoritative step state, elapsed time and freshness", async () => {
  Date.now = () => NOW
  seed()
  const { ctx } = context()
  const { app } = await renderPanel(ctx)
  try {
    const frame = markSelected(app.captureSpans())
    console.log(`--- workflow panel\n${frame}`)
    expect(frame).toContain("workflow · ultra running")
    expect(frame).toContain("updated 2s ago · 2/5 done · 1 running · 1 waiting · 1 failed")
    expect(frame).toMatch(/✓ Plan the change\s+done · planner · 4s/)
    expect(frame).toMatch(/✓ Explore: question 0\s+done · explore · 30s/)
    expect(frame).toMatch(/× Repair 1\/3\s+failed · attempt 2 · general · 10s/)
    expect(frame).toContain("◌ Verify: bun test")
    // The selected running row is old: the panel says so, but keeps the state running.
    expect(frame).toMatch(/▸\s+◐ Explore: question 1\s+running · explore · 1m · no update 5m/)
    expect(frame).toContain("no update for 5m — heuristic, not a failure")
    // The MVP is read-only.
    expect(frame).not.toMatch(/retry|pause|cancel/i)
  } finally {
    app.renderer.destroy()
  }
})

test("the panel stays readable in a narrow pane by clipping, not dropping state", async () => {
  Date.now = () => NOW
  seed()
  const { ctx } = context()
  const { app } = await renderPanel(ctx, panelInput({ width: 34 }), { width: 34, height: 20 })
  try {
    const frame = app.captureCharFrame()
    console.log(`--- workflow panel narrow\n${frame}`)
    expect(frame).toContain("workflow · ultra")
    expect(frame).toContain("running")
    expect(frame).toContain("esc close")
  } finally {
    app.renderer.destroy()
  }
})

test("enter opens the session behind the row and row selection follows the keyboard", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, press, nav, toasts } = context()
  const { app } = await renderPanel(ctx)
  try {
    press("return")
    expect(nav).toEqual([{ type: "session", sessionID: "ses_e1" }])
    press("up")
    await app.renderOnce()
    expect(markSelected(app.captureSpans())).toMatch(/▸\s+✓ Explore: question 0/)
    press("return")
    expect(toasts).toEqual(["No session behind this row yet"])
    expect(nav).toHaveLength(1)
  } finally {
    app.renderer.destroy()
  }
})

test("a blocked task names its unfinished dependencies and stays visibly blocked", async () => {
  Date.now = () => NOW
  setRuns("ses_v", [run])
  setSteps(run.id, [
    step("phase#1", "phase", "Implement", "completed"),
    step("guide", "task", "Guard the merge", "running", { updated: NOW - 1_000 }, { taskID: "tsk_guard" }),
  ])
  setTasks("ses_v", [
    task("tsk_guard", "blocked", {
      title: "Guard the merge",
      dependencies: ["tsk_done", "tsk_wait"],
      time: { created: 0, updated: NOW - 500 },
    }),
    task("tsk_done", "completed", { title: "Already done" }),
    task("tsk_wait", "running", { title: "Fetch fixture" }),
  ])
  const { ctx } = context()
  const { app } = await renderPanel(ctx)
  try {
    const frame = markSelected(app.captureSpans())
    console.log(`--- workflow panel blocked\n${frame}`)
    expect(frame).toMatch(/⊘ Guard the merge\s+blocked/)
    expect(frame).toContain("blocked by Fetch fixture")
    expect(frame).not.toContain("Already done")
    expect(frame).toContain("0/1 done · 1 blocked")
  } finally {
    app.renderer.destroy()
  }
})

test("phase groups collapse without losing their runtime state", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, press } = context()
  const { app } = await renderPanel(ctx)
  try {
    press("up")
    press("up")
    press("up")
    press("up")
    await app.renderOnce()
    expect(markSelected(app.captureSpans())).toMatch(/▸ ✓ ▾ Plan/)
    expect(app.captureCharFrame()).toContain("Plan the change")
    press("space")
    await app.renderOnce()
    const collapsed = markSelected(app.captureSpans())
    expect(collapsed).toMatch(/▸ ✓ ▸ Plan/)
    expect(collapsed).not.toContain("Plan the change")
    // Collapsing hides rows; it never rewrites the run's counts.
    expect(collapsed).toContain("2/5 done")
    press("space")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("Plan the change")
  } finally {
    app.renderer.destroy()
  }
})

test("a broken connection is reported as unverified freshness, never as worker failure", async () => {
  Date.now = () => NOW
  seed()
  const { ctx } = context({ connection: () => "reconnecting" })
  const { app } = await renderPanel(ctx)
  try {
    const frame = markSelected(app.captureSpans())
    console.log(`--- workflow panel reconnecting\n${frame}`)
    expect(frame).toContain("reconnecting · last state 2s ago")
    expect(frame).toMatch(/◐ Explore: question 1\s+running/)
    expect(frame).not.toContain("× Explore: question 1")
  } finally {
    app.renderer.destroy()
  }
})

test("fullscreen drops the split-only hint and escape closes the panel", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, press } = context()
  const { app, closes } = await renderPanel(ctx, panelInput({ presentation: "fullscreen" }))
  try {
    const frame = app.captureCharFrame()
    expect(frame).toContain("esc close")
    expect(frame).not.toContain("f fullscreen")
    press("escape")
    expect(closes()).toBe(1)
  } finally {
    app.renderer.destroy()
  }
})

test("the panel says when the session has no workflow instead of inventing one", async () => {
  Date.now = () => NOW
  setRuns("ses_v", [])
  setSteps(run.id, [])
  setTasks("ses_v", [])
  const { ctx, press } = context()
  const { app, closes } = await renderPanel(ctx)
  try {
    const frame = app.captureCharFrame()
    expect(frame).toContain("No workflow in this session")
    expect(frame).not.toContain("ultra")
    press("escape")
    expect(closes()).toBe(1)
  } finally {
    app.renderer.destroy()
  }
})

test("the preference is off by default and the toggle persists both directions", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, runCommand, opened, closed, dispatched, stores } = context()
  const syncs: string[] = []
  const app = await testRender(() => (
    <box>
      <WorkflowPanelControl context={ctx} onSync={async (id) => void syncs.push(id)} />
    </box>
  ))
  try {
    await app.renderOnce()
    const preference = () => (stores.get("panel")?.[0] as { enabled: boolean } | undefined)?.enabled
    expect(preference()).toBe(false)
    expect(opened).toEqual([])

    await runCommand("workflow.panel")
    await app.renderOnce()
    expect(syncs).toEqual(["ses_v"])
    expect(opened).toEqual(["workflow"])
    expect(preference()).toBe(true)

    await runCommand("workflow.panel")
    expect(closed).toHaveLength(1)
    expect(preference()).toBe(false)
    expect(dispatched).toEqual(["pane.focus.left"])
  } finally {
    app.renderer.destroy()
  }
})

test("the enabled preference reopens the panel when entering a session with a run", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, opened } = context()
  const preference = ctx.storage.store("panel", { initial: { enabled: true } }) as unknown as readonly [
    { enabled: boolean },
    (mutation: (draft: { enabled: boolean }) => void) => Promise<void>,
  ]
  await preference[1]((draft) => {
    draft.enabled = true
  })
  const app = await testRender(() => (
    <box>
      <WorkflowPanelControl context={ctx} onSync={async () => {}} />
    </box>
  ))
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual(["workflow"])
  } finally {
    app.renderer.destroy()
  }
})

test("auto-open waits for the session's runs and skips sessions without any", async () => {
  Date.now = () => NOW
  const [route, setRoute] = createSignal<Route>({ type: "session", sessionID: "ses_b" })
  const { ctx, opened } = context({ route })
  const preference = ctx.storage.store("panel", { initial: { enabled: true } }) as unknown as readonly [
    { enabled: boolean },
    (mutation: (draft: { enabled: boolean }) => void) => Promise<void>,
  ]
  await preference[1]((draft) => {
    draft.enabled = true
  })
  const app = await testRender(() => (
    <box>
      <WorkflowPanelControl context={ctx} onSync={async () => {}} />
    </box>
  ))
  try {
    await app.renderOnce()
    expect(opened).toEqual([])
    setRuns("ses_b", [])
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual([])
    // A run that starts later in the same session does not steal the pane.
    setRuns("ses_b", [{ ...run, id: "wfr_b", sessionID: "ses_b" }])
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual([])

    // Entering a session whose runs are already known with a run present opens once.
    setRoute({ type: "session", sessionID: "ses_c" })
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual([])
    setRuns("ses_v", [run])
    setRoute({ type: "session", sessionID: "ses_v" })
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual(["workflow"])
  } finally {
    app.renderer.destroy()
  }
})

test("closing persists the preference off and returns focus to the session", async () => {
  Date.now = () => NOW
  const { ctx, closed, dispatched, stores } = context()
  const preference = ctx.storage.store("panel", { initial: { enabled: true } }) as unknown as readonly [
    { enabled: boolean },
    (mutation: (draft: { enabled: boolean }) => void) => Promise<void>,
  ]
  await preference[1]((draft) => {
    draft.enabled = true
  })
  closeWorkflowPanel(ctx)
  expect(closed).toHaveLength(1)
  expect(dispatched).toEqual(["pane.focus.left"])
  expect((stores.get("panel")?.[0] as { enabled: boolean }).enabled).toBe(false)
})

test("a panel belonging to another session is replaced, not closed, by the toggle", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, runCommand, opened, closed, stores, setPanel } = context()
  setPanel({ name: "workflow", sessionID: "ses_other" })
  const app = await testRender(() => (
    <box>
      <WorkflowPanelControl context={ctx} onSync={async () => {}} />
    </box>
  ))
  try {
    await app.renderOnce()
    await runCommand("workflow.panel")
    expect(closed).toEqual([])
    expect(opened).toEqual(["workflow"])
    expect((stores.get("panel")?.[0] as { enabled: boolean }).enabled).toBe(true)
  } finally {
    app.renderer.destroy()
  }
})

test("auto-open is not skipped by a panel opened for another session", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, opened, setPanel } = context()
  const preference = ctx.storage.store("panel", { initial: { enabled: true } }) as unknown as readonly [
    { enabled: boolean },
    (mutation: (draft: { enabled: boolean }) => void) => Promise<void>,
  ]
  await preference[1]((draft) => {
    draft.enabled = true
  })
  setPanel({ name: "workflow", sessionID: "ses_other" })
  const app = await testRender(() => (
    <box>
      <WorkflowPanelControl context={ctx} onSync={async () => {}} />
    </box>
  ))
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(opened).toEqual(["workflow"])
  } finally {
    app.renderer.destroy()
  }
})

test("a run that recorded no steps says so without inventing any", async () => {
  Date.now = () => NOW
  setSteps(run.id, [])
  setTasks("ses_v", [])
  setRuns("ses_v", [run])
  const { ctx } = context()
  const { app } = await renderPanel(ctx)
  try {
    expect(app.captureCharFrame()).toContain("No steps recorded yet")
    setRuns("ses_v", [{ ...run, status: "completed", time: { created: NOW - 5_000, updated: NOW, completed: NOW } }])
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("This run recorded no steps")
  } finally {
    app.renderer.destroy()
  }
})

test("the palette save entry is enabled only for a dynamic run with a script", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, command, runCommand, claims, saves, toasts } = context()
  const setup = orchestration.setup(ctx)
  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <box>{claims.filter((claim) => claim.target === "app").map((claim) => claim.render({} as never))}</box>
      </ConfigProvider>
    ),
    { width: 80, height: 20 },
  )
  try {
    await app.renderOnce()
    const save = command("workflow.save")
    expect(save).toBeDefined()
    const enabled = () => (typeof save!.enabled === "function" ? save!.enabled() : save!.enabled !== false)
    expect(enabled()).toBe(false)

    setRuns("ses_v", [{ ...run, id: "wfr_dyn", source: "dynamic", path: "/tmp/dynamic-check.ts" }])
    expect(enabled()).toBe(true)
    await runCommand("workflow.save")
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(saves).toEqual([{ runID: "wfr_dyn", name: "saved-name", scope: "global" }])
    expect(toasts).toContain("Saved saved-name")
  } finally {
    app.renderer.destroy()
    if (typeof setup === "function") await setup()
  }
})

test("the palette workflow entry opens the launcher for this session", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, runCommand, claims, shown } = context()
  const setup = orchestration.setup(ctx)
  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <box>{claims.filter((claim) => claim.target === "app").map((claim) => claim.render({} as never))}</box>
      </ConfigProvider>
    ),
    { width: 80, height: 20 },
  )
  try {
    await app.renderOnce()
    await runCommand("workflow.run")
    expect(shown).toHaveLength(1)
    const launcher = await testRender(() => <box>{shown[0]!()}</box>, { width: 100, height: 30 })
    try {
      await new Promise((resolve) => setTimeout(resolve, 50))
      await launcher.renderOnce()
      const frame = launcher.captureCharFrame()
      console.log(`--- palette launcher\n${frame}`)
      expect(frame).toContain("ultra")
      expect(frame).toContain("phases · Plan · Explore · Implement")
    } finally {
      launcher.renderer.destroy()
    }
  } finally {
    app.renderer.destroy()
    if (typeof setup === "function") await setup()
  }
})

test("the session.panel slot renders the panel only for the workflow content name", async () => {
  Date.now = () => NOW
  seed()
  const { ctx, claims } = context()
  const setup = orchestration.setup(ctx)
  const claim = claims.find((item) => item.target === "session.panel")
  expect(claim).toBeDefined()
  const input = (name: string) => ({
    name,
    sessionID: "ses_v",
    width: 50,
    presentation: "panel",
    focused: true,
    focus: () => {},
    close: () => {},
    toggleFullscreen: () => {},
  })
  const app = await testRender(() => <box>{claim!.render(input("workflow") as never)}</box>, {
    width: 100,
    height: 20,
  })
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("workflow · ultra")
  } finally {
    app.renderer.destroy()
  }
  const other = await testRender(() => <box>{claim!.render(input("something-else") as never)}</box>, {
    width: 100,
    height: 20,
  })
  try {
    await other.renderOnce()
    expect(other.captureCharFrame()).not.toContain("workflow · ultra")
  } finally {
    other.renderer.destroy()
  }
  if (typeof setup === "function") await setup()
})
