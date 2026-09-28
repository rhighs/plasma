/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import type { JSX } from "solid-js"
import { ConfigProvider } from "../../src/config"
import { Keymap } from "../../src/context/keymap"
import { ThemeProvider, useTheme } from "../../src/context/theme"
import { Logo } from "../../src/component/logo"
import { HomeIntro, examples, tips } from "../../src/feature-plugins/home/intro"
import { DialogHelp, helpSections } from "../../src/ui/dialog-help"
import { DialogProvider, useDialog } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { wordmark } from "../../src/logo"
import { emptyThemeSource } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const render = (fn: () => JSX.Element, width: number, height: number) =>
  testRender(
    () => (
      <TestTuiContexts>
        <ConfigProvider config={createTuiResolvedConfig()}>
          <Keymap.Provider>
            <ThemeProvider source={emptyThemeSource}>
              <ToastProvider>
                <DialogProvider>{fn()}</DialogProvider>
              </ToastProvider>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width, height },
  )

test("wordmark is custom lowercase letterforms within 40 columns", () => {
  expect(wordmark.length).toBeGreaterThanOrEqual(3)
  expect(wordmark.length).toBeLessThanOrEqual(5)
  for (const line of wordmark) expect(line.length + 3).toBeLessThanOrEqual(40)
  expect(wordmark.join("")).not.toMatch(/[█▀▄]/)
})

test("large logo paints only the mark in the accent", async () => {
  let theme!: ReturnType<typeof useTheme>
  const app = await render(
    () => {
      theme = useTheme()
      return <Logo />
    },
    60,
    8,
  )
  try {
    const frame = await app.waitForFrame((f) => f.includes("◆"))
    expect(frame).toContain(wordmark[1])
    const spans = app.captureSpans()
    const accent = theme.hue.accent[200]
    const painted = spans.lines.flatMap((line) => line.spans.filter((s) => s.fg.equals(accent) && s.text.trim()))
    expect(painted.map((s) => s.text.trim())).toEqual(["◆"])
  } finally {
    app.renderer.destroy()
  }
})

test("compact logo is one line with version", async () => {
  const app = await render(() => <Logo compact version="1.2.3" />, 40, 3)
  try {
    await app.waitForFrame((f) => f.includes("◆"))
    expect(app.captureCharFrame().split("\n")[0].trimEnd()).toBe("◆ supercode · 1.2.3")
  } finally {
    app.renderer.destroy()
  }
})

for (const width of [80, 120]) {
  test(`home intro shows logo, location, examples and a tip at ${width} columns`, async () => {
    const app = await render(() => <HomeIntro directory="~/opencode" branch="main" />, width, 30)
    try {
      const frame = await app.waitForFrame((f) => f.includes("try"))
      console.log(`home intro ${width}x30\n${frame}`)
      expect(frame).toContain(wordmark[1])
      expect(frame).toContain("~/opencode (main)")
      for (const [cmd] of examples) expect(frame).toContain(cmd)
      expect(tips.some((tip) => frame.includes(tip))).toBe(true)
    } finally {
      app.renderer.destroy()
    }
  })
}

test("home intro falls back to the one-line mark on short terminals", async () => {
  const app = await render(() => <HomeIntro directory="~/opencode" branch="main" />, 60, 14)
  try {
    const frame = await app.waitForFrame((f) => f.includes("◆"))
    expect(frame).toContain("◆ supercode · ~/opencode (main)")
    expect(frame).not.toContain(wordmark[1])
  } finally {
    app.renderer.destroy()
  }
})

test("help sections map every feature area", () => {
  const titles = helpSections(() => undefined).map((s) => s.title)
  expect(titles).toEqual(["autonomy", "workflows", "goals", "tasks & agents", "context", "skills", "settings"])
  const withKeys = helpSections((id) => (id === "command.palette.show" ? "ctrl+p" : undefined))
  expect(withKeys.at(-1)).toEqual({ title: "shortcuts", rows: [["ctrl+p", "all commands"]] })
})

for (const width of [80, 120]) {
  test(`help dialog renders the feature map at ${width} columns`, async () => {
    let dialog!: ReturnType<typeof useDialog>
    const app = await render(
      () => {
        dialog = useDialog()
        return <box />
      },
      width,
      60,
    )
    try {
      await app.waitFor(() => dialog !== undefined)
      dialog.replace(() => <DialogHelp />)
      await app.waitForFrame((frame) => frame.includes("autonomy") && frame.includes("/settings"))
      const frame = app.captureCharFrame()
      console.log(`help ${width}x60\n${frame}`)
      for (const text of [
        "/workflow ultra <task>",
        "/goal set <criteria>",
        "/tasks",
        "@file",
        "/btw",
        "skills install",
        "/settings",
      ])
        expect(frame).toContain(text)
    } finally {
      app.renderer.destroy()
    }
  })
}
