/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { onMount } from "solid-js"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"
import type { ToastOptions } from "../../src/ui/toast"

async function mount(root: string, opts: Omit<ToastOptions, "duration">) {
  const state = path.join(root, "state")
  await mkdir(state, { recursive: true })
  const [{ ConfigProvider }, { ThemeProvider }, { Toast, ToastProvider, useToast }] = await Promise.all([
    import("../../src/config"),
    import("../../src/context/theme"),
    import("../../src/ui/toast"),
  ])
  function Show() {
    const toast = useToast()
    onMount(() => toast.show({ ...opts, duration: 60_000 }))
    return <Toast />
  }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={root} paths={{ home: root, state, worktree: root }}>
        <ConfigProvider config={createTuiResolvedConfig()}>
          <ThemeProvider source={emptyThemeSource}>
            <ToastProvider>
              <Show />
            </ToastProvider>
          </ThemeProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 12 },
  )
  app.renderer.start()
  await app.waitForFrame((frame) => frame.includes(opts.message.slice(0, 20)))
  return app
}

test("toast is one restrained line with a state glyph and no side borders", async () => {
  await using tmp = await tmpdir()
  const app = await mount(tmp.path, { title: "Plugin failed", message: "see logs", variant: "error" })
  try {
    const frame = app.captureCharFrame()
    const line = frame.split("\n").find((l) => l.includes("see logs"))!
    expect(line).toContain("× Plugin failed · see logs")
    expect(frame).not.toContain("┃")
  } finally {
    app.renderer.destroy()
  }
})

test("warning toast wraps within its width", async () => {
  await using tmp = await tmpdir()
  const message =
    "tmux escape-time is 500ms, so Esc will lag. Add `set -sg escape-time 10` to ~/.tmux.conf and reload tmux."
  const app = await mount(tmp.path, { message, variant: "warning" })
  try {
    const frame = await app.waitForFrame((f) => f.includes("reload tmux."))
    expect(frame).toContain("! tmux escape-time is 500ms")
  } finally {
    app.renderer.destroy()
  }
})
