/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import type { SessionInfo } from "@supercode/client"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../../src/config"
import { ClientProvider } from "../../src/context/client"
import { DataProvider, useData } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { RouteProvider } from "../../src/context/route"
import { ThemeProvider } from "../../src/context/theme"
import { DialogSessionGoal } from "../../src/component/dialog-session-goal"
import { DialogProvider } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createApi, createEventStream, createFetch } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const info = (metadata: SessionInfo["metadata"]): SessionInfo => ({
  id: "ses_goal",
  projectID: "project",
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  outcome: "succeeded",
  time: { created: 0, updated: 0 },
  location: { directory: "/project" },
  metadata,
})

test("session goal dialog shows evidence recorded while it is open", async () => {
  await using temporary = await tmpdir()
  const api = createApi(createFetch(() => undefined, createEventStream()).fetch)
  let data!: ReturnType<typeof useData>
  function Goal() {
    data = useData()
    data.session.remember(
      info({ goal: { text: "Ship the parser", status: "active", acceptance: ["tests pass"] } }),
    )
    return <DialogSessionGoal sessionID="ses_goal" onCommand={() => {}} />
  }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={temporary.path} paths={{ state: temporary.path }}>
        <ConfigProvider config={createTuiResolvedConfig({}, { terminal: false })}>
          <RouteProvider initialRoute={{ type: "session", sessionID: "ses_goal" }}>
            <ClientProvider api={api}>
              <DataProvider directory={temporary.path}>
                <ThemeProvider source={emptyThemeSource}>
                  <Keymap.Provider>
                    <ToastProvider>
                      <DialogProvider>
                        <Goal />
                      </DialogProvider>
                    </ToastProvider>
                  </Keymap.Provider>
                </ThemeProvider>
              </DataProvider>
            </ClientProvider>
          </RouteProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 100, height: 30 },
  )
  try {
    await app.waitForFrame((frame) => frame.includes("accept: tests pass") && frame.includes("Pause"))
    data.session.remember(
      info({
        goal: {
          text: "Ship the parser",
          status: "paused",
          acceptance: ["tests pass"],
          evidence: { "tests pass": { status: "met", evidence: "bun test green", time: 1 } },
        },
      }),
    )
    await app.waitForFrame((frame) => frame.includes("✓ tests pass — bun test green"))
    const frame = app.captureCharFrame()
    expect(frame).toContain("Resume")
    expect(frame).not.toContain("Pause")
  } finally {
    app.renderer.destroy()
  }
})
