/** @jsxImportSource @opentui/solid */
import { InputRenderable, TextAttributes } from "@opentui/core"
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { onMount, type JSX } from "solid-js"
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

async function mount(root: string, width: number, height: number, view: "select" | "confirm" | "prompt") {
  const state = path.join(root, "state")
  await mkdir(state, { recursive: true })
  const cfg = createTuiResolvedConfig()
  const [
    { ConfigProvider },
    { ThemeProvider },
    { Keymap },
    { DialogProvider, useDialog },
    { DialogSelect },
    { DialogConfirm },
    { DialogPrompt },
    { ToastProvider },
  ] = await Promise.all([
    import("../../src/config"),
    import("../../src/context/theme"),
    import("../../src/context/keymap"),
    import("../../src/ui/dialog"),
    import("../../src/ui/dialog-select"),
    import("../../src/ui/dialog-confirm"),
    import("../../src/ui/dialog-prompt"),
    import("../../src/ui/toast"),
  ])

  function Fixture() {
    const dialog = useDialog()
    const views: Record<typeof view, () => JSX.Element> = {
      select: () => <DialogSelect title="Select model" options={models} current="gpt5" />,
      confirm: () => <DialogConfirm title="Delete session" message="This cannot be undone." />,
      prompt: () => <DialogPrompt title="Rename session" placeholder="name" />,
    }
    onMount(() => dialog.replace(views[view]))
    return <text>transcript line</text>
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
  const title = { select: "Select model", confirm: "Delete session", prompt: "Rename session" }[view]
  await app.waitForFrame((frame) => frame.includes(title))
  return app
}

function sheet(frame: string) {
  const lines = frame.split("\n")
  const top = lines.findIndex((line) => line.startsWith("──"))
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
    expect(lines[top]!.trimEnd()).toBe("─".repeat(width))
    expect(lines[top + 1]!.startsWith("  Select model")).toBe(true)
    expect(frame).not.toContain("┃")
    const selected = lines.find((line) => line.includes("gpt-5"))!
    expect(selected.startsWith("  ✓ gpt-5")).toBe(true)
    expect(frame).not.toContain("▎")
    expect(lines.find((line) => line.includes("claude-opus-4-5"))!.startsWith("    claude-opus-4-5")).toBe(true)
    const footer = lines.findLast((line) => line.trim().length > 0)!
    expect(footer).toContain("enter select")
    expect(footer).toContain(" · ")
    expect(footer).toContain("esc close")
    expect(lines.indexOf(footer)).toBeGreaterThanOrEqual(height - 2)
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
        .lines.find((line) => line.spans.some((span) => span.text.includes(name)))!
        .spans.find((span) => span.text.includes(name))!
        .bg.toInts()
    const idle = bg("claude-opus-4-5")
    await app.mockInput.typeText("opus")
    const frame = await app.waitForFrame((frame) => frame.includes("    claude-opus-4-5") && !frame.includes("gpt-5"))
    expect(frame).not.toContain("▎")
    expect(frame).not.toContain("›")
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
    expect(lines[top + 1]!.startsWith("  Delete session")).toBe(true)
    expect(frame).toContain("This cannot be undone.")
    expect(frame).toContain("› Confirm")
    expect(frame).toContain("esc cancel")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt renders as a bottom sheet with a key hint footer", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "prompt")
  try {
    const frame = app.captureCharFrame()
    const { lines, top } = sheet(frame)
    expect(top).toBeGreaterThan(12)
    expect(lines[top + 1]!.startsWith("  Rename session")).toBe(true)
    expect(frame).toContain("esc close")
  } finally {
    app.renderer.destroy()
  }
})

test("clicking above the sheet closes it", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, 80, 24, "confirm")
  try {
    await app.mockMouse.click(10, 2)
    await app.waitForFrame((frame) => !frame.includes("Delete session"))
  } finally {
    app.renderer.destroy()
  }
})
