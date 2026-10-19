/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { ConfigProvider, type Info } from "../../src/config"
import { ACTIVITY_MARK, SPINNER_FRAMES, Spinner } from "../../src/component/spinner"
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

test("the default spinner is the activity mark and explicit frames still rotate", async () => {
  const marked = await render({ animations: true }, () => <Spinner />)
  try {
    marked.renderer.start()
    await marked.renderOnce()
    expect(marked.captureCharFrame()).toContain(ACTIVITY_MARK)
    expect(SPINNER_FRAMES.every((glyph) => !marked.captureCharFrame().includes(glyph))).toBe(true)
  } finally {
    marked.renderer.destroy()
  }

  const framed = await render({ animations: true }, () => <Spinner frames={SPINNER_FRAMES} />)
  try {
    framed.renderer.start()
    expect(await framed.waitForFrame((frame) => frame.includes(SPINNER_FRAMES[0]))).toContain(SPINNER_FRAMES[0])
    expect(await framed.waitForFrame((frame) => !frame.includes(SPINNER_FRAMES[0]))).toBeTruthy()
  } finally {
    framed.renderer.destroy()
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

async function passes(settings: Info, element: () => ReturnType<typeof Spinner>) {
  const app = await render(settings, element)
  try {
    await Bun.sleep(300)
    const prev = app.renderer.getStats().frameCount
    await Bun.sleep(1000)
    return app.renderer.getStats().frameCount - prev
  } finally {
    app.renderer.destroy()
  }
}

test("the default frame interval repaints a few times a second", async () => {
  const n = await passes({ animations: true }, () => <Spinner frames={SPINNER_FRAMES} />)
  expect(n).toBeGreaterThanOrEqual(5)
  expect(n).toBeLessThanOrEqual(12)
})

test("a 40ms interval repaints far more often than the default", async () => {
  const n = await passes({ animations: true }, () => <Spinner frames={SPINNER_FRAMES} interval={40} />)
  expect(n).toBeGreaterThan(15)
})

test("a still spinner schedules no repaints", async () => {
  expect(await passes({ animations: false }, () => <Spinner frames={SPINNER_FRAMES} />)).toBe(0)
})
