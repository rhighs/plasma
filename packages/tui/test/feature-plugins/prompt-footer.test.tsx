/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { Context } from "@supercode/plugin/tui/context"
import { createSignal } from "solid-js"
import { PromptFooter } from "../../src/feature-plugins/prompt/footer"

const base = RGBA.fromInts(200, 200, 200)
const muted = RGBA.fromInts(100, 100, 100)
const accent = RGBA.fromInts(61, 90, 254)

function makeContext(input: {
  running?: string[]
  shells?: number
  metadata?: () => Record<string, unknown>
  parentID?: () => string | undefined
  dispatched?: string[]
}) {
  return {
    location: { directory: "/workspace" },
    theme: { text: { base, muted }, hue: { accent: { 500: accent } } },
    keymap: {
      shortcuts: (id: string) => (id === "command.palette.show" ? ["ctrl+p"] : id === "session.child.first" ? ["ctrl+j"] : []),
      dispatch: (id: string) => input.dispatched?.push(id),
    },
    data: {
      session: {
        family: () => ["session", ...(input.running ?? [])],
        status: (id: string) => (input.running?.includes(id) ? "running" : "idle"),
        get: () => ({
          id: "session",
          location: { directory: "/workspace" },
          metadata: input.metadata?.() ?? {},
          parentID: input.parentID?.(),
        }),
        cost: () => 1,
        message: { list: () => [] },
      },
      shell: {
        list: () => Array.from({ length: input.shells ?? 0 }, () => ({ metadata: { sessionID: "session" } })),
      },
      location: { model: { list: () => [] } },
    },
  } as unknown as Context
}

test("prompt footer shows autonomy, running agents and the palette key", async () => {
  const dispatched: string[] = []
  const context = makeContext({ running: ["a", "b"], shells: 1, dispatched })
  const app = await testRender(
    () => <PromptFooter context={context} sessionID="session" mode="normal" showDetails={true} />,
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("◆ auto · 2 agents · 1 shell · ctrl+p")
    expect(frame).not.toContain("$1.00")
    expect(frame).not.toContain("ctrl+j")
    const spans = app.captureSpans().lines.flatMap((line) => line.spans)
    expect(spans.find((span) => span.text.includes("◆ auto"))?.fg.toInts()).toEqual(accent.toInts())
    expect(spans.find((span) => span.text.includes("agents"))?.fg.toInts()).toEqual(muted.toInts())

    const col = frame.split("\n")[0]!.indexOf("2 agents")
    await app.mockMouse.click(col + 1, 0)
    expect(dispatched).toEqual(["session.child.first"])
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer hides agents when none run and details when asked", async () => {
  const [showDetails, setShowDetails] = createSignal(true)
  const [sessionID, setSessionID] = createSignal<string | undefined>("session")
  const app = await testRender(
    () => (
      <PromptFooter context={makeContext({})} sessionID={sessionID()} mode="normal" showDetails={showDetails()} />
    ),
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("◆ auto · ctrl+p")
    expect(app.captureCharFrame()).not.toContain("agent")

    setShowDetails(false)
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("◆ auto")
    expect(app.captureCharFrame()).not.toContain("ctrl+p")

    setShowDetails(true)
    setSessionID(undefined)
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("◆ auto · ctrl+p")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shows the session goal and its status", async () => {
  const [metadata, setMetadata] = createSignal<Record<string, unknown>>({
    goal: { text: "Ship the parser", status: "active" },
  })
  const [parentID, setParentID] = createSignal<string | undefined>()
  const app = await testRender(
    () => (
      <PromptFooter
        context={makeContext({ metadata, parentID })}
        sessionID="session"
        mode="normal"
        showDetails={true}
      />
    ),
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("goal: Ship the parser · ◆ auto · ctrl+p")
    expect(app.captureCharFrame()).not.toContain("(active)")

    setMetadata({ goal: { text: "Ship the parser", status: "paused" } })
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("goal: Ship the parser (paused)")

    setParentID("parent")
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("goal:")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer truncates a long goal at 80 columns", async () => {
  const [metadata] = createSignal<Record<string, unknown>>({
    goal: { text: "Refactor the authentication module to use tokens everywhere", status: "paused" },
  })
  const app = await testRender(
    () => <PromptFooter context={makeContext({ metadata })} sessionID="session" mode="normal" showDetails={true} />,
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toMatch(/goal: Refactor the[^·]*… \(paused\) · ◆ auto · ctrl\+p/)
    expect(frame).not.toContain("everywhere")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shows the shell exit hint in shell mode", async () => {
  const app = await testRender(
    () => <PromptFooter context={makeContext({})} sessionID="session" mode="shell" showDetails={true} />,
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("esc exit shell mode")
    expect(app.captureCharFrame()).not.toContain("◆ auto")
  } finally {
    app.renderer.destroy()
  }
})
