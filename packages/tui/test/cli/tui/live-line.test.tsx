/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { resolveTheme, selectTheme } from "@supercode/theme/tui"
import { expect, test } from "bun:test"
import { LiveLine } from "../../../src/component/progress/live-line"
import { retryActivity } from "../../../src/component/progress/verb"
import { supercodeV2 } from "../../fixture/themes"

const theme = resolveTheme(selectTheme(supercodeV2, "dark"))

test("the live line is a meta strip: tokens before cost before elapsed, then the interrupt command", async () => {
  const app = await testRender(
    () => <LiveLine theme={theme} pulse="›" tokens={3_000} cost={1.234} elapsed={62_000} />,
    { width: 120, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Working")
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("› · ↓3k · $1.23 · 1m02 · ctrl+c interrupt")
  } finally {
    app.renderer.destroy()
  }
})

test("a turn whose running step the transcript renders adds no activity to the live line", async () => {
  // The route omits the activity whenever the turn's own row is already on screen (the Thinking
  // header, a tool block, streaming text), so the line falls back to the meta strip.
  const app = await testRender(() => <LiveLine theme={theme} pulse="›" elapsed={19_000} />, {
    width: 80,
    height: 1,
  })
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("› · 19s · ctrl+c interrupt")
    expect(app.captureCharFrame()).not.toContain("thinking")
  } finally {
    app.renderer.destroy()
  }
})

test("an unspent session shows no money and no fallback activity", async () => {
  const app = await testRender(() => <LiveLine theme={theme} pulse="›" cost={0} elapsed={0} />, {
    width: 80,
    height: 1,
  })
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("› · 0s · ctrl+c interrupt")
    expect(app.captureCharFrame()).not.toContain("$")
    expect(app.captureCharFrame().match(/working/gi)).toBeNull()
  } finally {
    app.renderer.destroy()
  }
})

test("narrow line truncates the activity before the meta strip", async () => {
  const app = await testRender(
    () => (
      <LiveLine
        theme={theme}
        pulse="›"
        activity={retryActivity({ attempt: 12, at: 605_000 }, 5_000)}
        tokens={3_000}
        cost={1.234}
        elapsed={62_000}
      />
    ),
    { width: 48, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Working")
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("› ")
    expect(frame).toContain("$1.23 · 1m02 · ctrl+c interrupt")
    expect(frame).toContain("↓3k")
    expect(frame).not.toContain("attempt 12")
  } finally {
    app.renderer.destroy()
  }
})

test.each([40, 30])("live status preserves the complete interrupt command at %d columns", async (width) => {
  const app = await testRender(() => <LiveLine theme={theme} pulse="›" cost={0} elapsed={62_000} />, {
    width,
    height: 1,
  })
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Working")
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("› ")
    expect(frame).toContain("ctrl+c interrupt")
    expect(frame).not.toContain("$0.00")
  } finally {
    app.renderer.destroy()
  }
})

test("initial guttered mount uses the live line width before showing metadata", async () => {
  const app = await testRender(
    () => (
      <box paddingLeft={2} paddingRight={2}>
        <LiveLine theme={theme} pulse="›" cost={0} elapsed={62_000} />
      </box>
    ),
    { width: 44, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Working")
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("› ")
    expect(frame).toContain("ctrl+c interrupt")
    expect(frame).not.toContain("$0.00")
  } finally {
    app.renderer.destroy()
  }
})

test("the live line starts at the transcript gutter, not inside it", async () => {
  const app = await testRender(
    () => (
      <box flexDirection="column" paddingLeft={2} paddingRight={2}>
        <text>transcript row</text>
        <LiveLine theme={theme} pulse="›" cost={1.234} elapsed={62_000} />
      </box>
    ),
    { width: 80, height: 2 },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    const [transcript, live] = app.captureCharFrame().split("\n")
    // Both rows sit at the container's gutter; the indicator adds no padding of its own.
    expect(transcript!.indexOf("transcript")).toBe(2)
    expect(live!.indexOf("›")).toBe(2)
  } finally {
    app.renderer.destroy()
  }
})

test("live status drops metadata when the available width narrows", async () => {
  const app = await testRender(
    () => <LiveLine theme={theme} pulse="›" cost={1.234} elapsed={62_000} />,
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("$1.23 · 1m02 · ctrl+c interrupt")

    app.resize(30, 1)
    const frame = await app.waitForFrame((frame) => frame.includes("ctrl+c interrupt") && !frame.includes("$1.23"))
    expect(frame).toContain("ctrl+c interrupt")
    expect(frame).not.toContain("$1.23")
  } finally {
    app.renderer.destroy()
  }
})

test("retry backoff renders in the activity slot with the attempt", async () => {
  expect(retryActivity({ attempt: 2, at: 10_000 }, 5_000)).toBe("Retrying in 5s · attempt 2")
  expect(retryActivity({ attempt: 2, at: 1_000 }, 5_000)).toBe("Retry due · attempt 2")
  const app = await testRender(
    () => (
      <LiveLine
        theme={theme}
        pulse="›"
        activity={retryActivity({ attempt: 2, at: 10_000 }, 5_000)}
        cost={1.234}
        elapsed={62_000}
      />
    ),
    { width: 120, height: 1 },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain(
      "› Retrying in 5s · attempt 2 · $1.23 · 1m02 · ctrl+c interrupt",
    )
  } finally {
    app.renderer.destroy()
  }
})

test("narrow retry lines truncate the backoff before the interrupt command", async () => {
  const app = await testRender(
    () => (
      <LiveLine
        theme={theme}
        pulse="›"
        activity={retryActivity({ attempt: 2, at: 605_000 }, 5_000)}
        cost={0}
        elapsed={0}
      />
    ),
    { width: 40, height: 1 },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("› ")
    expect(frame).toContain("ctrl+c interrupt")
    expect(frame).not.toContain("$0.00")
    expect(frame).not.toContain("attempt 2")
  } finally {
    app.renderer.destroy()
  }
})
