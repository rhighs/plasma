/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { Context } from "@supercode/plugin/tui/context"
import { ConfigProvider } from "../../src/config"
import { SidebarContext } from "../../src/feature-plugins/sidebar/context"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

function context(options?: { cost?: number; tokens?: number }) {
  const color = RGBA.fromInts(200, 200, 200)
  return {
    theme: { text: { base: color, muted: color } },
    renderer: { widthMethod: "unicode" },
    data: {
      session: {
        get: () => ({ location: { directory: "/workspace" } }),
        cost: () => options?.cost ?? 0,
        message: {
          list: () =>
            options?.tokens
              ? [
                  {
                    id: "message",
                    type: "assistant",
                    model: { providerID: "provider", id: "model" },
                    tokens: {
                      input: options.tokens,
                      output: 0,
                      reasoning: 0,
                      cache: { read: 0, write: 0 },
                    },
                  },
                ]
              : [],
        },
      },
      location: {
        model: {
          list: () => [{ providerID: "provider", id: "model", limit: { input: 2_000, context: 4_000 } }],
        },
      },
    },
  } as unknown as Context
}

const render = (value: Context, width: number) =>
  testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <SidebarContext context={value} sessionID="session" />
      </ConfigProvider>
    ),
    { width, height: 8 },
  )

test("sidebar omits context before usage is available", async () => {
  const app = await render(context(), 42)

  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("context")
    expect(app.captureCharFrame()).not.toContain("Not measured")
  } finally {
    app.renderer.destroy()
  }
})

test("sidebar shows available context usage as text on narrow terminals", async () => {
  const app = await render(context({ tokens: 1234 }), 42)

  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("context")
    expect(frame).toContain("1,234 tokens")
    expect(frame).not.toContain("⣀")
  } finally {
    app.renderer.destroy()
  }
})

test("sidebar shows a per-step trend and current percent on wide terminals", async () => {
  const app = await render(context({ tokens: 1234 }), 140)

  try {
    await app.renderOnce()
    const frame = app.captureCharFrame()
    expect(frame).toContain("context")
    expect(frame).toContain("62%")
    expect(frame).toContain("⣀")
    expect(frame).not.toContain("1,234 tokens")
  } finally {
    app.renderer.destroy()
  }
})
