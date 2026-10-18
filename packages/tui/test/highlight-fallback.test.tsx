/** @jsxImportSource @opentui/solid */
import { afterEach, expect, test } from "bun:test"
import { getTreeSitterClient, SyntaxStyle, TreeSitterClient } from "@opentui/core"
import { testRender } from "@opentui/solid"
import type { SessionMessageAssistant } from "@supercode/client"
import { ConfigProvider } from "../src/config"
import { ThemeProvider } from "../src/context/theme"
import { ReasoningPart } from "../src/routes/session/message-parts"
import { context } from "../src/routes/session/render-context"
import { createTimelineAnchors } from "../src/routes/session/anchors"
import { boundHighlighting } from "../src/util/highlight"
import { createAppFixture } from "./fixture/app"
import { emptyThemeSource, tmpdir } from "./fixture/fixture"
import { TestTuiContexts } from "./fixture/tui-environment"
import { createTuiResolvedConfig } from "./fixture/tui-runtime"

const cleanup: (() => unknown)[] = []
afterEach(async () => {
  await Promise.all(cleanup.splice(0).map((fn) => fn()))
})

async function stalledClient() {
  const dir = await tmpdir()
  const client = new TreeSitterClient({
    dataPath: dir.path,
    workerPath: new URL("./fixture/stalled-highlight-worker.ts", import.meta.url).href,
  })
  cleanup.push(
    () => client.destroy(),
    () => dir[Symbol.asyncDispose](),
  )
  return client
}

async function renderCode(client: TreeSitterClient, content: string) {
  // The same options opentui's markdown uses for a fence while the answer is still streaming.
  const app = await testRender(
    () => (
      <code
        filetype="typescript"
        streaming
        drawUnstyledText={false}
        syntaxStyle={SyntaxStyle.fromStyles({ default: { fg: "#ffffff" } })}
        content={content}
        treeSitterClient={client}
      />
    ),
    { width: 60, height: 4 },
  )
  cleanup.push(() => app.renderer.destroy())
  await app.renderOnce()
  return app
}

test("a streaming fence whose highlight never settles shows plain text after the timeout", async () => {
  const unbounded = await renderCode(await stalledClient(), "const unbounded = 1")
  const client = await stalledClient()
  boundHighlighting(client, { maxLength: 1024, timeout: 100 })
  const bounded = await renderCode(client, "const bounded = 1")
  expect(bounded.captureCharFrame()).not.toContain("const bounded")

  await Bun.sleep(300)
  await unbounded.renderOnce()
  await bounded.renderOnce()
  expect(unbounded.captureCharFrame()).not.toContain("const unbounded")
  expect(bounded.captureCharFrame()).toContain("const bounded = 1")
})

test("oversized content and a stalled worker skip highlighting instead of queueing", async () => {
  const client = await stalledClient()
  boundHighlighting(client, { maxLength: 16, timeout: 100 })

  const started = performance.now()
  expect(await client.highlightOnce("x".repeat(17), "typescript")).toEqual({ highlights: [] })
  expect(performance.now() - started).toBeLessThan(50)

  expect(await client.highlightOnce("const a = 1", "typescript")).toMatchObject({ highlights: [] })
  const next = performance.now()
  expect(await client.highlightOnce("const b = 2", "typescript")).toEqual({ highlights: [] })
  expect(performance.now() - next).toBeLessThan(50)
})

test("streaming reasoning text is visible before any highlight arrives", async () => {
  const config = createTuiResolvedConfig({ animations: false })
  const message: SessionMessageAssistant = {
    id: "msg_reasoning",
    type: "assistant",
    agent: "build",
    model: { providerID: "fixture", id: "fixture" },
    time: { created: 0 },
    content: [{ type: "reasoning", text: "Plain thought body", time: { created: 0 } }],
  }
  const part = message.content[0]
  if (part?.type !== "reasoning") throw new Error("Expected a reasoning part")
  const app = await testRender(
    () => (
      <TestTuiContexts>
        <ConfigProvider config={config}>
          <ThemeProvider source={emptyThemeSource}>
            <context.Provider
              value={{
                width: 60,
                terminal: { width: 60, height: 12 },
                sessionID: "fixture",
                anchors: createTimelineAnchors(),
                groupExpanded: () => false,
                setGroupExpanded: () => {},
                thinkingMode: () => "show",
                markdownMode: () => "rendered",
                groupExploration: () => true,
                legacyTurns: () => false,
                diffWrapMode: () => "word",
                models: () => [],
                messageIndex: () => undefined,
                searchHit: () => undefined,
                config,
                mutatePending: async () => true,
                pendingDelivery: () => undefined,
              }}
            >
              <ReasoningPart last part={part} message={message} />
            </context.Provider>
          </ThemeProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 60, height: 12 },
  )
  cleanup.push(() => app.renderer.destroy())
  // The header and body mount together once the theme resolves. The first frame showing the
  // header is the body's first render pass; a highlight reply needs another event-loop turn.
  for (let i = 0; i < 100 && !app.captureCharFrame().includes("Thinking"); i++) {
    await Bun.sleep(5)
    await app.renderOnce()
  }
  expect(app.captureCharFrame()).toContain("Thinking")
  expect(app.captureCharFrame()).toContain("Plain thought body")
})

test("the app bounds the shared highlighter", async () => {
  await using state = await tmpdir()
  await using app = await createAppFixture({ state: state.path })
  await app.waitForFrame((frame) => /^(?:\s*│)?\s*› /m.test(frame))
  const started = performance.now()
  expect(await getTreeSitterClient().highlightOnce("# heading\n\n**bold**\n".repeat(5_000), "markdown")).toEqual({
    highlights: [],
  })
  expect(performance.now() - started).toBeLessThan(50)
})
