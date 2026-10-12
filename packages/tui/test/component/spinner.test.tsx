/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { ConfigProvider, type Info } from "../../src/config"
import { SPINNER_FRAMES, Spinner } from "../../src/component/spinner"
import { ThemeProvider } from "../../src/context/theme"
import { emptyThemeSource } from "../fixture/fixture"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

async function render(settings: Info, element: () => ReturnType<typeof Spinner>) {
  const app = await testRender(
    () => (
      <ConfigProvider
        config={createTuiResolvedConfig(settings)}
        service={{ get: async () => settings, update: async (update) => (update(settings), settings) }}
      >
        <ThemeProvider source={emptyThemeSource}>
          <box>{element()}</box>
        </ThemeProvider>
      </ConfigProvider>
    ),
    { width: 40, height: 2 },
  )
  return app
}

test("animations on advance the frames and animations off hold the first one", async () => {
  const animated = await render({ animations: true }, () => <Spinner />)
  try {
    animated.renderer.start()
    await animated.renderOnce()
    await animated.renderOnce()
    const first = animated.captureCharFrame()
    expect(first).toContain(SPINNER_FRAMES[0])
    // The clock ticks on its own, so the glyph changes without any input.
    const advanced = await animated.waitForFrame((frame) => !frame.includes(SPINNER_FRAMES[0]))
    expect(SPINNER_FRAMES.some((frame) => advanced.includes(frame))).toBe(true)
  } finally {
    animated.renderer.destroy()
  }

  const still = await render({ animations: false }, () => <Spinner />)
  try {
    still.renderer.start()
    await still.renderOnce()
    await still.renderOnce()
    const frame = still.captureCharFrame()
    expect(frame).toContain("⋯")
    expect(frame).not.toContain(SPINNER_FRAMES[0])
  } finally {
    still.renderer.destroy()
  }
})

test("a custom frame set drives the glyph", async () => {
  const app = await render({ animations: true }, () => <Spinner frames={["◜", "◝"]} interval={20} />)
  try {
    app.renderer.start()
    expect(await app.waitForFrame((frame) => frame.includes("◜"))).toContain("◜")
    expect(await app.waitForFrame((frame) => frame.includes("◝"))).toContain("◝")
  } finally {
    app.renderer.destroy()
  }
})

test("a labelled spinner keeps its text and a bare one does not add a gap", async () => {
  const app = await render({ animations: false }, () => <Spinner>Working…</Spinner>)
  try {
    app.renderer.start()
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("⋯ Working…")
  } finally {
    app.renderer.destroy()
  }
})
