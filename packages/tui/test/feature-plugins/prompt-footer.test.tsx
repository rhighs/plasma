/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { SessionMessageInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { createSignal } from "solid-js"
import { PromptFooter } from "../../src/feature-plugins/prompt/footer"

const base = RGBA.fromInts(200, 200, 200)
const muted = RGBA.fromInts(100, 100, 100)
const secondary = RGBA.fromInts(120, 160, 200)

function makeContext(input: {
  running?: string[]
  shells?: number
  metadata?: () => Record<string, unknown>
  parentID?: () => string | undefined
  dispatched?: string[]
  messages?: SessionMessageInfo[]
}) {
  return {
    location: { directory: "/workspace" },
    theme: { text: { base, muted, action: { secondary: { base: secondary } } } },
    keymap: {
      shortcuts: (id: string) => (id === "command.palette.show" ? ["ctrl+p"] : id === "agents.focus" ? ["ctrl+j"] : []),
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
        message: { list: () => input.messages ?? [] },
      },
      shell: {
        list: () => Array.from({ length: input.shells ?? 0 }, () => ({ metadata: { sessionID: "session" } })),
      },
      location: { model: { list: () => [] } },
    },
  } as unknown as Context
}

test("prompt footer is empty without a visible goal", async () => {
  const [showDetails, setShowDetails] = createSignal(true)
  const [sessionID, setSessionID] = createSignal<string | undefined>("session")
  const app = await testRender(
    () => (
      <PromptFooter
        context={makeContext({ running: ["a"] })}
        sessionID={sessionID()}
        mode="normal"
        showDetails={showDetails()}
      />
    ),
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("")

    setShowDetails(false)
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("")

    setShowDetails(true)
    setSessionID(undefined)
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("")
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
    expect(app.captureCharFrame().trim()).toBe("◎ goal: Ship the parser")
    expect(app.captureCharFrame()).not.toContain("› auto")
    const spans = app.captureSpans().lines.flatMap((line) => line.spans)
    expect(spans.find((span) => span.text.includes("goal: Ship the parser"))?.fg.toInts()).toEqual(muted.toInts())

    setMetadata({ goal: { text: "Ship the parser", status: "paused" } })
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("goal: Ship the parser (paused)")
    expect(app.captureCharFrame()).not.toContain("› auto")

    setParentID("parent")
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("")

    setParentID(undefined)
    setMetadata({ goal: { text: "Ship the parser", status: "completed" } })
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer's goal clock counts running time from the transcript", async () => {
  const [metadata] = createSignal<Record<string, unknown>>({
    goal: { text: "Ship the parser", status: "active" },
  })
  const started = Date.now() - 120_000
  const messages: SessionMessageInfo[] = [{ type: "user", id: "goal-start", text: "Go", time: { created: started } }]
  const app = await testRender(
    () => (
      <PromptFooter
        context={makeContext({ metadata, messages })}
        sessionID="session"
        mode="normal"
        showDetails={true}
      />
    ),
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    await app.renderOnce()
    expect(app.captureCharFrame()).toMatch(/◎ goal: Ship the parser · 2m\d{0,2}/)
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
    expect(frame.trim()).toMatch(/^goal: Refactor.*… \(paused\)$/)
    expect(frame).not.toContain("everywhere")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shows the ultracode badge", async () => {
  const [metadata, setMetadata] = createSignal<Record<string, unknown>>({ ultracode: true })
  const app = await testRender(
    () => <PromptFooter context={makeContext({ metadata })} sessionID="session" mode="normal" showDetails={true} />,
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("ultracode on (/effort)")
    const spans = app.captureSpans().lines.flatMap((line) => line.spans)
    expect(spans.find((span) => span.text.includes("ultracode"))?.fg.toInts()).toEqual(secondary.toInts())
    setMetadata({})
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("ultracode")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shows the shell exit hint in shell mode", async () => {
  const app = await testRender(
    () => (
      <PromptFooter
        context={makeContext({ metadata: () => ({ goal: { text: "Ship the parser", status: "active" } }) })}
        sessionID="session"
        mode="shell"
        showDetails={true}
      />
    ),
    { width: 80, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("esc exit shell mode")
    expect(app.captureCharFrame()).not.toContain("goal:")
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shortens the shell exit hint in narrow terminals", async () => {
  const app = await testRender(
    () => <PromptFooter context={makeContext({})} sessionID="session" mode="shell" showDetails={true} />,
    { width: 40, height: 1 },
  )
  try {
    await app.renderOnce()
    expect(app.captureCharFrame().trim()).toBe("esc shell")
  } finally {
    app.renderer.destroy()
  }
})
