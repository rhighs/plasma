/** @jsxImportSource @opentui/solid */
import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { WorkflowDefinition, WorkflowRun } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import { WorkflowLauncher } from "../../src/feature-plugins/orchestration/dialog-workflow"
import { builtinTheme } from "../../src/theme"
import { markSelected } from "../fixture/selection"

const NOW = 2_000_000
const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

type Layer = {
  enabled?: () => boolean
  commands?: { bind?: string; enabled?: boolean | (() => boolean); run: () => unknown }[]
}

const definitions: WorkflowDefinition[] = [
  {
    name: "ultra",
    description: "Plan, explore, implement and verify a task",
    source: "builtin",
    phases: [{ title: "Plan" }, { title: "Explore" }, { title: "Implement" }, { title: "Verify" }],
  },
  {
    name: "dynamic-check",
    description: "Smoke the change",
    source: "project",
    path: ".supercode/workflows/dynamic-check.ts",
  },
]

const recent: WorkflowRun = {
  id: "wfr_dyn",
  sessionID: "ses_other",
  workflow: "dynamic-check",
  source: "dynamic",
  path: "/tmp/dynamic-check.ts",
  input: "smoke the CLI",
  status: "completed",
  time: { created: NOW - 90_000, updated: NOW - 60_000, completed: NOW - 60_000 },
}

function setup(
  options: {
    definitions?: WorkflowDefinition[]
    runs?: WorkflowRun[]
    remembered?: Record<string, string>
    input?: string
    name?: string
  } = {},
) {
  const layers: (() => Layer)[] = []
  const prompts: { title: string; value?: string }[] = []
  const starts: unknown[] = []
  const saves: unknown[] = []
  const opened: [string, string][] = []
  const cleared: number[] = []
  const toasts: string[] = []
  const stores = new Map<
    string,
    readonly [Record<string, unknown>, (mutation: (draft: Record<string, unknown>) => void) => Promise<void>]
  >()
  const store = (key: string, input: { initial: Record<string, unknown> }) => {
    const found = stores.get(key)
    if (found) return found
    const value = { ...input.initial }
    const entry = [
      value,
      async (mutation: (draft: Record<string, unknown>) => void) => void mutation(value),
    ] as const
    stores.set(key, entry)
    return entry
  }
  // Seed the memory the same way a previous run would have written it.
  store("workflow.inputs", { initial: options.remembered ?? {} })
  const ctx = {
    theme,
    storage: { store, memory: store },
    ui: {
      dialog: {
        show: () => {},
        clear: () => void cleared.push(cleared.length + 1),
        prompt: async (input: { title: string; value?: string }) => {
          prompts.push({ title: input.title, value: input.value })
          return input.title === "Save workflow" ? (options.name ?? "dynamic-check") : (options.input ?? "add retry")
        },
        select: async () => "global",
      },
      toast: { show: (input: { message: string }) => void toasts.push(input.message) },
      router: { navigate: () => {} },
    },
    keymap: { layer: (fn: () => Layer) => layers.push(fn) },
    client: {
      workflow: {
        definition: { list: async () => options.definitions ?? [] },
        recent: async () => options.runs ?? [],
        start: async (input: unknown) => {
          starts.push(input)
          return { ...recent, id: "wfr_new", workflow: (input as { workflow: string }).workflow }
        },
        save: async (input: unknown) => {
          saves.push(input)
          return { name: "dynamic-check", source: "global", path: "/tmp/dynamic-check.ts" }
        },
      },
    },
  } as unknown as Context
  const press = (key: string) => {
    for (const fn of layers.toReversed()) {
      const layer = fn()
      if (layer.enabled && !layer.enabled()) continue
      const command = layer.commands?.find(
        (item) =>
          item.bind?.split(",").includes(key) &&
          (typeof item.enabled === "function" ? item.enabled() : item.enabled !== false),
      )
      if (command) return void command.run()
    }
  }
  return { ctx, press, prompts, starts, saves, opened, cleared, toasts, stores }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 150))

async function renderLauncher(input: Parameters<typeof setup>[0] = {}) {
  Date.now = () => NOW
  const state = setup(input)
  const app = await testRender(
    () => (
      <WorkflowLauncher
        context={state.ctx}
        sessionID="ses_v"
        onOpenRun={(sessionID, runID) => state.opened.push([sessionID, runID])}
      />
    ),
    { width: 100, height: 30 },
  )
  await settle()
  await app.renderOnce()
  return { ...state, app }
}

const realNow = Date.now
afterEach(() => {
  Date.now = realNow
})

test("lists workflows with their phases and recent runs across sessions", async () => {
  const { app } = await renderLauncher({ definitions, runs: [recent] })
  try {
    const frame = app.captureCharFrame()
    console.log(`--- launcher\n${frame}`)
    expect(frame).toContain("workflows")
    expect(frame).toContain("ultra")
    expect(frame).toContain("Plan, explore, implement and verify a task")
    expect(frame).toContain("builtin")
    expect(frame).toContain("phases · Plan · Explore · Implement · Verify")
    expect(frame).toContain("dynamic-check")
    expect(frame).toContain(".supercode/workflows/dynamic-check.ts")
    expect(frame).toContain("recent runs")
    expect(frame).toContain("smoke the CLI")
    expect(frame).toContain("completed")
    expect(frame).toContain("1m")
    expect(frame).toContain("ses_other")
  } finally {
    app.renderer.destroy()
  }
})

test("filtering narrows both sections by name, description or phase", async () => {
  const { app } = await renderLauncher({ definitions, runs: [recent] })
  try {
    await app.mockInput.typeText("verify")
    await app.renderOnce()
    const byPhase = app.captureCharFrame()
    console.log(`--- launcher filtered by phase\n${byPhase}`)
    expect(byPhase).toContain("ultra")
    expect(byPhase).not.toContain("dynamic-check")
    // A section with no matches is hidden, not left as an empty header.
    expect(byPhase).not.toContain("recent runs")
  } finally {
    app.renderer.destroy()
  }
})

test("filtering by a run's input keeps only that run", async () => {
  const { app } = await renderLauncher({ definitions, runs: [recent] })
  try {
    await app.mockInput.typeText("smoke the CLI")
    await app.renderOnce()
    const frame = app.captureCharFrame()
    console.log(`--- launcher filtered by input\n${frame}`)
    expect(frame).toContain("smoke the CLI")
    expect(frame).toContain("recent runs")
    expect(frame).not.toContain("ultra")
    expect(frame).not.toContain(".supercode/workflows/dynamic-check.ts")
  } finally {
    app.renderer.destroy()
  }
})

test("enter on a definition starts it with the typed input and remembers it", async () => {
  const { app, press, prompts, starts, stores } = await renderLauncher({ definitions, runs: [] })
  try {
    expect(markSelected(app.captureSpans())).toMatch(/▸\s+ultra/)
    press("return")
    await settle()
    expect(prompts).toEqual([{ title: "ultra", value: undefined }])
    expect(starts).toEqual([{ sessionID: "ses_v", workflow: "ultra", input: "add retry" }])
    expect((stores.get("workflow.inputs")?.[0] as Record<string, string>).ultra).toBe("add retry")
  } finally {
    app.renderer.destroy()
  }
})

test("the last input used for a workflow pre-fills its next run prompt", async () => {
  const { app, press, prompts, starts } = await renderLauncher({
    definitions,
    runs: [],
    remembered: { ultra: "fix the flaky test" },
  })
  try {
    press("return")
    await settle()
    expect(prompts).toEqual([{ title: "ultra", value: "fix the flaky test" }])
    expect(starts).toEqual([{ sessionID: "ses_v", workflow: "ultra", input: "add retry" }])
  } finally {
    app.renderer.destroy()
  }
})

test("enter on a recent run closes the launcher and opens its page", async () => {
  const { app, press, opened, cleared } = await renderLauncher({ definitions, runs: [recent] })
  try {
    press("down")
    press("down")
    await app.renderOnce()
    expect(markSelected(app.captureSpans())).toMatch(/▸\s+dynamic-check\s+smoke the CLI/)
    press("return")
    expect(opened).toEqual([["ses_other", "wfr_dyn"]])
    expect(cleared).toHaveLength(1)
  } finally {
    app.renderer.destroy()
  }
})

test("an empty history renders an empty-state line instead of a blank dialog", async () => {
  const { app } = await renderLauncher({ definitions, runs: [] })
  try {
    const frame = app.captureCharFrame()
    console.log(`--- launcher empty history\n${frame}`)
    expect(frame).toContain("recent runs")
    expect(frame).toContain("no recent runs yet")
    expect(frame).toContain("ultra")
  } finally {
    app.renderer.destroy()
  }
})

test("alt+s saves the selected dynamic run and stays disabled elsewhere", async () => {
  const { app, press, saves } = await renderLauncher({ definitions, runs: [recent] })
  try {
    press("alt+s")
    await settle()
    expect(saves).toEqual([])
    press("down")
    press("down")
    await app.renderOnce()
    press("alt+s")
    await settle()
    expect(saves).toEqual([{ runID: "wfr_dyn", name: "dynamic-check", scope: "global" }])
  } finally {
    app.renderer.destroy()
  }
})
