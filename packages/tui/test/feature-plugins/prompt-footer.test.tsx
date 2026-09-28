/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { RGBA, TextRenderable } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { Context } from "@supercode/plugin/tui/context"
import { createSignal } from "solid-js"
import { PromptFooter } from "../../src/feature-plugins/prompt/footer"

test("prompt footer separates simultaneous subagent, shell, and usage status", async () => {
  const color = RGBA.fromInts(200, 200, 200)
  const subdued = RGBA.fromInts(100, 100, 100)
  const dispatched: string[] = []
  const context = {
    location: { directory: "/workspace" },
    theme: {
      text: {
        base: color,
        muted: subdued,
      },
    },
    keymap: {
      shortcuts: (id: string) =>
        id === "session.child.first" ? ["ctrl+j"] : id === "command.palette.show" ? ["ctrl+p"] : [],
      dispatch: (id: string) => dispatched.push(id),
    },
    data: {
      session: {
        family: () => ["session", "child"],
        status: (id: string) => (id === "child" ? "running" : "idle"),
        get: () => ({ id: "session", location: { directory: "/workspace" } }),
        cost: () => 1,
        message: { list: () => [] },
      },
      shell: {
        list: () => [{ metadata: { sessionID: "session" } }],
      },
      location: {
        model: { list: () => [] },
      },
    },
  } as unknown as Context
  const app = await testRender(
    () => <PromptFooter context={context} sessionID="session" mode="normal" showDetails={true} />,
    {
      width: 80,
      height: 2,
    },
  )

  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("ctrl+j 1 subagent · 1 shell · $1.00")
    expect(app.captureCharFrame()).toContain("ctrl+p commands")

    await app.mockMouse.moveTo(2, 0)
    const live = app.renderer.root.getChildren()[0]?.getChildren()[0]?.getChildren()[0]
    expect(live).toBeInstanceOf(TextRenderable)
    expect((live as TextRenderable).fg.toInts()).toEqual(color.toInts())

    await app.mockMouse.click(2, 0)
    expect(dispatched).toEqual(["session.child.first"])
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer can hide details", async () => {
  const color = RGBA.fromInts(200, 200, 200)
  const accent = RGBA.fromInts(10, 120, 250)
  const context = {
    location: { directory: "/workspace" },
    theme: {
      text: {
        base: color,
        muted: color,
      },
      hue: { accent: { 500: accent } },
    },
    keymap: {
      shortcuts: (id: string) => {
        if (id === "command.palette.show") return ["ctrl+p"]
        return []
      },
    },
    data: {
      session: {
        family: () => ["session"],
        status: () => "running",
        get: () => ({ id: "session", location: { directory: "/workspace" } }),
        cost: () => 1,
        message: {
          list: () => [
            {
              id: "message",
              type: "assistant",
              model: { providerID: "provider", id: "model" },
              tokens: { input: 1_000, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            },
          ],
        },
      },
      shell: { list: () => [] },
      location: {
        model: { list: () => [{ providerID: "provider", id: "model", limit: { context: 10_000 } }] },
      },
    },
  } as unknown as Context
  const [showDetails, setShowDetails] = createSignal(true)
  const [sessionID, setSessionID] = createSignal<string | undefined>("session")
  const app = await testRender(
    () => (
      <box width="100%" flexDirection="row" justifyContent="space-between" gap={2}>
        <PromptFooter
          context={context}
          sessionID={sessionID()}
          mode="normal"
          showDetails={showDetails()}
        />
      </box>
    ),
    {
      width: 80,
      height: 1,
    },
  )

  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("1.0K (10%) · $1.00")
    expect(app.captureCharFrame()).toContain("ctrl+p commands")

    setShowDetails(false)
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).not.toContain("1.0K (10%)")
    expect(frame).not.toContain("$1.00")
    expect(frame).not.toContain("ctrl+p commands")

    setSessionID(undefined)
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("◆ auto")

    setShowDetails(true)
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("◆ auto")
    expect(app.captureCharFrame()).not.toContain("ask/auto")
    const span = app
      .captureSpans()
      .lines.flatMap((line) => line.spans)
      .find((item) => item.text.includes("◆ auto"))
    expect(span?.fg.toInts()).toEqual(accent.toInts())
  } finally {
    app.renderer.destroy()
  }
})

test("prompt footer shows the session goal and its status", async () => {
  const color = RGBA.fromInts(200, 200, 200)
  const [metadata, setMetadata] = createSignal<Record<string, unknown>>({
    goal: { text: "Ship the parser", status: "active" },
  })
  const [parentID, setParentID] = createSignal<string | undefined>()
  const context = {
    location: { directory: "/workspace" },
    theme: { text: { base: color, muted: color }, hue: { accent: { 500: color } } },
    keymap: { shortcuts: (id: string) => (id === "command.palette.show" ? ["ctrl+p"] : []) },
    data: {
      session: {
        family: () => ["session"],
        status: () => "idle",
        get: () => ({
          id: "session",
          location: { directory: "/workspace" },
          metadata: metadata(),
          parentID: parentID(),
        }),
        cost: () => 0,
        message: { list: () => [] },
      },
      shell: { list: () => [] },
      location: { model: { list: () => [] } },
    },
  } as unknown as Context
  const app = await testRender(
    () => <PromptFooter context={context} sessionID="session" mode="normal" showDetails={true} />,
    { width: 80, height: 1 },
  )

  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("goal: Ship the parser")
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

test("prompt footer keeps usage and cost and truncates a long goal at 80 columns", async () => {
  const color = RGBA.fromInts(200, 200, 200)
  const [metadata, setMetadata] = createSignal<Record<string, unknown>>({
    goal: { text: "Refactor the authentication module to use tokens", status: "paused" },
  })
  const context = {
    location: { directory: "/workspace" },
    theme: { text: { base: color, muted: color }, hue: { accent: { 500: color } } },
    keymap: { shortcuts: (id: string) => (id === "command.palette.show" ? ["ctrl+p"] : []) },
    data: {
      session: {
        family: () => ["session"],
        status: () => "idle",
        get: () => ({ id: "session", location: { directory: "/workspace" }, metadata: metadata() }),
        cost: () => 1.23,
        message: {
          list: () => [
            {
              id: "message",
              type: "assistant",
              model: { providerID: "provider", id: "model" },
              tokens: { input: 44_000, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            },
          ],
        },
      },
      shell: { list: () => [] },
      location: {
        model: { list: () => [{ providerID: "provider", id: "model", limit: { context: 200_000 } }] },
      },
    },
  } as unknown as Context
  const app = await testRender(
    () => (
      <box width="100%" flexDirection="row" justifyContent="space-between" gap={2}>
        <text>~/workspace</text>
        <PromptFooter context={context} sessionID="session" mode="normal" showDetails={true} />
      </box>
    ),
    { width: 80, height: 1 },
  )

  try {
    await app.renderOnce()
    const paused = app.captureCharFrame()
    expect(paused).toContain("44.0K (22%) · $1.23 · goal: Refac")
    expect(paused).toContain("… (paused)")
    expect(paused).not.toContain("to use tokens")

    setMetadata({ goal: { text: "Refactor the authentication module to use tokens", status: "active" } })
    await app.renderOnce()
    const active = app.captureCharFrame()
    expect(active).toContain("44.0K (22%) · $1.23 · goal: Refactor the")
    expect(active).toMatch(/goal: Refactor the[^·]*…/)

    setMetadata({ goal: { text: "Fix it", status: "active" } })
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("44.0K (22%) · $1.23 · goal: Fix it")

    setMetadata({})
    await app.renderOnce()
    expect(app.captureCharFrame()).toContain("44.0K (22%) · $1.23")
    expect(app.captureCharFrame()).toContain("ctrl+p commands")
  } finally {
    app.renderer.destroy()
  }
})
