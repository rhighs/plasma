/** @jsxImportSource @opentui/solid */
import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { SessionMessageAssistant } from "@supercode/client"
import { ConfigProvider } from "../src/config"
import { ThemeProvider } from "../src/context/theme"
import { ReasoningPart } from "../src/routes/session/message-parts"
import { context } from "../src/routes/session/render-context"
import { createTimelineAnchors } from "../src/routes/session/anchors"
import { emptyThemeSource } from "./fixture/fixture"
import { TestTuiContexts } from "./fixture/tui-environment"
import { createTuiResolvedConfig } from "./fixture/tui-runtime"

const cleanup: (() => unknown)[] = []
afterEach(async () => {
  await Promise.all(cleanup.splice(0).map((fn) => fn()))
})

// A thought's summary title and elapsed time share the header row; the body holds
// only the reasoning text, so the title never repeats on its own line below.
async function renderThought(text: string, waitFor: string) {
  const config = createTuiResolvedConfig({ animations: false, session: { thinking: "show" } })
  const message: SessionMessageAssistant = {
    id: "msg_reasoning",
    type: "assistant",
    agent: "build",
    model: { providerID: "fixture", id: "fixture" },
    time: { created: 0, completed: 5_000 },
    content: [{ type: "reasoning", text, time: { created: 0, completed: 2_303 } }],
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
                width: 100,
                terminal: { width: 100, height: 12 },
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
    { width: 100, height: 12 },
  )
  cleanup.push(() => app.renderer.destroy())
  for (let i = 0; i < 200; i++) {
    const frame = app.captureCharFrame()
    if (frame.includes("Thought:") && frame.includes(waitFor)) break
    await Bun.sleep(5)
    await app.renderOnce()
  }
  return app.captureCharFrame()
}

test("a thought title shares the header row with its elapsed time", async () => {
  const frame = await renderThought("**Starting Astra subagent implementation**", "Thought:")
  const lines = frame.split("\n")
  const header = lines.find((line) => line.includes("Thought:"))
  expect(header).toContain("Starting Astra subagent implementation")
  expect(header).toContain("2.3s")
  expect(lines.filter((line) => line.includes("Starting Astra subagent implementation"))).toHaveLength(1)
})

test("a thought with a body keeps the title out of the body", async () => {
  const frame = await renderThought(
    "**Inspecting workflow status**\n\nChecked the run list and the diff.",
    "Checked the run list and the diff.",
  )
  const lines = frame.split("\n")
  const header = lines.find((line) => line.includes("Thought:"))
  expect(header).toContain("Inspecting workflow status")
  expect(header).toContain("2.3s")
  expect(lines.filter((line) => line.includes("Inspecting workflow status"))).toHaveLength(1)
  expect(frame).toContain("Checked the run list and the diff.")
  expect(frame).not.toContain("│")
})
