/** @jsxImportSource @opentui/solid */
import { InputRenderable, TextAttributes } from "@opentui/core"
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { createSignal, onMount, type JSX } from "solid-js"
import { sheetHeight } from "../../src/ui/layout"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const models = [
  { title: "claude-opus-4-5", value: "opus", description: "Anthropic", category: "Recent" },
  { title: "gpt-5", value: "gpt5", description: "OpenAI", category: "Recent" },
  ...Array.from({ length: 30 }, (_, idx) => ({
    title: `model-${idx}`,
    value: `m${idx}`,
    description: "Provider",
    category: "All",
  })),
]

async function mount(
  root: string,
  width: number,
  height: number,
  view: "select" | "confirm" | "prompt" | "alert" | "help" | "export",
  size?: "xlarge",
  onExport?: (options: unknown) => void,
) {
  const state = path.join(root, "state")
  await mkdir(state, { recursive: true })
  const cfg = createTuiResolvedConfig()
  const [
    { ConfigProvider },
    { ThemeProvider },
    { Keymap },
    { DialogProvider, DialogSheet, useDialog },
    { DialogSelect },
    { DialogConfirm },
    { DialogPrompt },
    { DialogAlert },
    { DialogHelp },
    { DialogExportOptions },
    { ToastProvider },
  ] = await Promise.all([
    import("../../src/config"),
    import("../../src/context/theme"),
    import("../../src/context/keymap"),
    import("../../src/ui/dialog"),
    import("../../src/ui/dialog-select"),
    import("../../src/ui/dialog-confirm"),
    import("../../src/ui/dialog-prompt"),
    import("../../src/ui/dialog-alert"),
    import("../../src/ui/dialog-help"),
    import("../../src/ui/dialog-export-options"),
    import("../../src/ui/toast"),
  ])

  function Fixture() {
    const dialog = useDialog()
    const views: Record<typeof view, () => JSX.Element> = {
      select: () => <DialogSelect title="Select model" options={models} current="gpt5" />,
      confirm: () => <DialogConfirm title="Delete session" message="This cannot be undone." />,
      prompt: () => <DialogPrompt title="Rename session" placeholder="name" />,
      alert: () => <DialogAlert title="Connection lost" message="Reconnect to continue." />,
      help: () => <DialogHelp />,
      export: () => <DialogExportOptions defaultThinking onConfirm={onExport} />,
    }
    onMount(() => dialog.replace(views[view], undefined, { size }))
    return (
      <box height="100%">
        <box flexGrow={1}>
          <text>transcript line</text>
        </box>
        <DialogSheet />
      </box>
    )
  }

  const app = await testRender(
    () => (
      <TestTuiContexts directory={root} paths={{ home: root, state, worktree: root }}>
        <ConfigProvider config={cfg}>
          <Keymap.Provider>
            <ThemeProvider source={emptyThemeSource}>
              <ToastProvider>
                <DialogProvider>
                  <Fixture />
                </DialogProvider>
              </ToastProvider>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width, height, kittyKeyboard: true },
  )
  app.renderer.start()
  const title = {
    select: "select model",
    confirm: "delete session",
    prompt: "rename session",
    alert: "connection lost",
    help: "help",
    export: "export session",
  }[view]
  await app.waitForFrame((frame) => frame.includes(title))
  return app
}

function sheet(frame: string) {
  const lines = frame.split("\n")
  const top = lines.findIndex((line) => line.trimStart().startsWith("──"))
  return { lines, top }
}

test("sheet heights stay within sixty percent unless the dialog asks to be tall", () => {
  expect(sheetHeight(24)).toBe(14)
  expect(sheetHeight(40)).toBe(24)
  expect(sheetHeight(24, "xlarge")).toBe(22)
  expect(sheetHeight(10)).toBe(8)
})

test.each([
  [80, 24],
  [120, 40],
])("select renders as a bottom sheet at %dx%d", async (width, height) => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, width, height, "select")
  try {
    await app.waitFor(() => app.renderer.currentFocusedEditor instanceof InputRenderable)
    const frame = app.captureCharFrame()
    const { lines, top } = sheet(frame)
    expect(lines[0]).toContain("transcript line")
    expect(top).toBeGreaterThanOrEqual(height - sheetHeight(height))
    expect(lines[top]!.trim()).toBe("─".repeat(width))
    expect(lines[top - 2]!.startsWith("  select model")).toBe(true)
    expect(frame).toContain("›")
    expect(frame).not.toContain("┃")
    const selected = lines.find((line) => line.includes("gpt-5"))!
    expect(selected.startsWith("  gpt-5")).toBe(true)
    expect(frame).not.toContain("▎")
    expect(lines.find((line) => line.includes("claude-opus-4-5"))!.startsWith("  claude-opus-4-5")).toBe(true)
    const footer = lines.findLast((line) => line.trim().length > 0)!
    expect(footer).toContain("enter select")
    expect(footer).toContain(" · ")
    expect(footer).toContain("esc close")
    expect(lines.indexOf(footer)).toBeGreaterThanOrEqual(height - 2)
  } finally {
    app.renderer.destroy()
  }
})

test("alert uses the shared full-width sheet frame", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 40, 16, "alert")
  try {
    const frame = app.captureCharFrame()
    const lines = frame.split("\n")
    expect(lines.find((line) => line.includes("connection lost"))?.startsWith(" ")).toBe(true)
    expect(lines.filter((line) => line.trim() === "─".repeat(40))).toHaveLength(2)
    expect(frame).toContain("Reconnect to continue.")
    expect(frame).toContain("enter ok · esc close")
  } finally {
    app.renderer.destroy()
  }
})

test("export actions activate the clicked row without prior pointer movement", async () => {
  await using tmp = await tmpdir()
  const confirmed: unknown[] = []
  const app = await mount(tmp.path, 80, 24, "export", undefined, (options) => confirmed.push(options))
  try {
    const lines = app.captureCharFrame().split("\n")
    const row = lines.findIndex((line) => line.trim() === "export")
    expect(row).toBeGreaterThanOrEqual(0)

    await app.mockMouse.click(lines[row]!.indexOf("export"), row)
    expect(confirmed).toEqual([{ action: "export", format: "markdown", thinking: true, tools: true, sanitize: false }])
  } finally {
    app.renderer.destroy()
  }
})

test("confirm exposes keyboard selection with the shared highlight-only row treatment", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "confirm")
  try {
    const backgrounds = () => {
      const spans = app.captureSpans().lines.flatMap((line) => line.spans)
      return {
        yes: spans.find((span) => span.text.includes("y yes"))?.bg.toInts(),
        no: spans.find((span) => span.text.includes("n no"))?.bg.toInts(),
      }
    }
    const initial = backgrounds()
    expect(initial.yes).toBeDefined()
    expect(initial.yes).not.toEqual(initial.no)

    app.mockInput.pressArrow("right")
    await app.renderOnce()
    const moved = backgrounds()
    expect(moved.yes).toEqual(initial.no)
    expect(moved.no).toEqual(initial.yes)
    expect(app.captureCharFrame()).toContain("←/→ choose · enter select · esc close")
  } finally {
    app.renderer.destroy()
  }
})

test("xlarge select keeps its footer and last item reachable under the sheet cap", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "select", "xlarge")
  try {
    await app.waitFor(() => app.renderer.currentFocusedEditor instanceof InputRenderable)
    for (let i = 0; i < 30; i++) app.mockInput.pressArrow("down")
    const frame = await app.waitForFrame((text) => text.includes("model-29"))
    const lines = frame.split("\n")
    expect(lines.findIndex((line) => line.includes("model-29"))).toBeGreaterThanOrEqual(24 - sheetHeight(24))
    expect(lines.findLastIndex((line) => line.includes("esc close"))).toBeGreaterThan(
      lines.findIndex((line) => line.includes("model-29")),
    )
    expect(lines.findLastIndex((line) => line.includes("enter select"))).toBeGreaterThan(
      lines.findIndex((line) => line.includes("model-29")),
    )
  } finally {
    app.renderer.destroy()
  }
})

test("navigation closes session sheets without closing a home sheet when entering a session", async () => {
  await using tmp = await tmpdir()
  const [
    { ConfigProvider },
    { ThemeProvider },
    { Keymap },
    { DialogProvider, DialogSheet, useDialog },
    { ToastProvider },
  ] = await Promise.all([
    import("../../src/config"),
    import("../../src/context/theme"),
    import("../../src/context/keymap"),
    import("../../src/ui/dialog"),
    import("../../src/ui/toast"),
  ])
  const [session, setSession] = createSignal<string | undefined>("first")
  let close = 0
  let dialog!: ReturnType<typeof useDialog>
  function Fixture() {
    dialog = useDialog()
    onMount(() =>
      dialog.replace(
        () => <text>first sheet</text>,
        () => close++,
      ),
    )
    return <DialogSheet />
  }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={tmp.path} paths={{ home: tmp.path, state: tmp.path, worktree: tmp.path }}>
        <ConfigProvider config={createTuiResolvedConfig()}>
          <Keymap.Provider>
            <ThemeProvider source={emptyThemeSource}>
              <ToastProvider>
                <DialogProvider scope={session}>
                  <Fixture />
                </DialogProvider>
              </ToastProvider>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 24, kittyKeyboard: true },
  )
  app.renderer.start()
  try {
    await app.waitForFrame((frame) => frame.includes("first sheet"))
    setSession("second")
    await app.waitForFrame((frame) => !frame.includes("first sheet"))
    expect(close).toBe(1)
    dialog.replace(
      () => <text>second sheet</text>,
      () => close++,
    )
    setSession(undefined)
    await app.waitForFrame((frame) => !frame.includes("second sheet"))
    expect(close).toBe(2)
    dialog.replace(
      () => <text>home sheet</text>,
      () => close++,
    )
    setSession("third")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("home sheet")
    expect(close).toBe(2)
    setSession("fourth")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("home sheet")
    expect(close).toBe(2)
  } finally {
    app.renderer.destroy()
  }
})

test("select marks the moved row with the highlight background only", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "select")
  try {
    await app.waitFor(() => app.renderer.currentFocusedEditor instanceof InputRenderable)
    const bg = (name: string) =>
      app
        .captureSpans()
        .lines.find((line) =>
          line.spans
            .map((span) => span.text)
            .join("")
            .includes(name),
        )!
        .spans.find((span) => span.text.trim().length > 0)!
        .bg.toInts()
    const idle = bg("claude-opus-4-5")
    await app.mockInput.typeText("opus")
    const frame = await app.waitForFrame((frame) => frame.includes("  claude-opus-4-5") && !frame.includes("gpt-5"))
    expect(frame).not.toContain("▎")
    // The search field's own marker is a ›, so assert the row marker's absence instead.
    expect(frame).not.toContain("› claude")
    expect(bg("claude-opus-4-5")).not.toEqual(idle)
  } finally {
    app.renderer.destroy()
  }
})

test("select bolds matched characters on unselected rows", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "select")
  try {
    await app.waitFor(() => app.renderer.currentFocusedEditor instanceof InputRenderable)
    await app.mockInput.typeText("model-1")
    await app.waitForFrame((frame) => frame.includes("model-10"))
    const line = app
      .captureSpans()
      .lines.find((l) => l.spans.some((span) => span.text.includes("model-10") || span.text === "0"))!
    const bold = line.spans.filter((span) => span.attributes & TextAttributes.BOLD).map((span) => span.text.trim())
    expect(bold).toContain("model-1")
    expect(bold).not.toContain("0")
  } finally {
    app.renderer.destroy()
  }
})

test.each([
  [80, 24],
  [120, 40],
])("confirm renders as a bottom sheet at %dx%d", async (width, height) => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, width, height, "confirm")
  try {
    const frame = app.captureCharFrame()
    const { lines, top } = sheet(frame)
    expect(top).toBeGreaterThan(height / 2)
    expect(lines[top - 1]!.startsWith("  delete session")).toBe(true)
    expect(frame).toContain("This cannot be undone.")
    expect(frame).toContain("y yes")
    expect(frame).toContain("n no")
    expect(frame).toContain("esc close")
  } finally {
    app.renderer.destroy()
  }
})

test.each([
  [80, 24, "  "],
  [40, 16, " "],
] as const)("prompt renders as a responsive bottom sheet at %dx%d", async (width, height, indent) => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, width, height, "prompt")
  try {
    const frame = app.captureCharFrame()
    const { lines, top } = sheet(frame)
    expect(top).toBeGreaterThan(height / 2)
    expect(lines[top - 1]!.startsWith(`${indent}rename session`)).toBe(true)
    expect(lines.filter((line) => line.trim() === "─".repeat(width))).toHaveLength(2)
    expect(frame).toContain("›")
    expect(frame).toContain("enter submit · esc close")
    expect(frame).toContain("esc close")
  } finally {
    app.renderer.destroy()
  }
})

test("clicking the transcript above the inline sheet leaves the sheet open", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "confirm")
  try {
    await app.mockMouse.click(10, 2)
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("delete session")
    expect(app.captureCharFrame()).toContain("transcript line")
  } finally {
    app.renderer.destroy()
  }
})

test("help keeps its close hint visible when scrolling through its final section", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "help")
  try {
    const frame = app.captureCharFrame()
    expect(frame).toContain("autonomy")
    expect(frame).toContain("esc close")
    for (let i = 0; i < 48; i++) {
      app.mockInput.pressArrow("down")
      await app.renderOnce()
    }
    await app.waitForFrame(
      (next) => next.includes("settings") && next.includes("/settings") && next.includes("esc close"),
    )
    const lines = app.captureCharFrame().split("\n")
    expect(lines.findLast((line) => line.trim().length > 0)).toContain("esc close")
  } finally {
    app.renderer.destroy()
  }
})
