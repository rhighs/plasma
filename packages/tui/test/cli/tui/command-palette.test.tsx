/** @jsxImportSource @opentui/solid */
import { InputRenderable } from "@opentui/core"
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { onMount } from "solid-js"
import { ConfigProvider, resolve, type Info, type Interface } from "../../../src/config"
import { CommandPaletteDialog } from "../../../src/component/command-palette"
import { Keymap } from "../../../src/context/keymap"
import { RouteProvider, useRoute } from "../../../src/context/route"
import { ThemeProvider } from "../../../src/context/theme"
import { DialogProvider, DialogSheet, useDialog } from "../../../src/ui/dialog"
import { ToastProvider } from "../../../src/ui/toast"
import { TestTuiContexts } from "../../fixture/tui-environment"
import { emptyThemeSource } from "../../fixture/fixture"

test("searches settings globally and opens the settings page on the matching row", async () => {
  let current: Info = {}
  const service: Interface = {
    get: async () => current,
    update: async (update) => {
      const draft = structuredClone(current)
      update(draft)
      current = draft
      return current
    },
  }

  function Fixture() {
    const dialog = useDialog()
    const route = useRoute()
    Keymap.createLayer(() => ({
      mode: "global",
      commands: [
        {
          id: "session.new",
          title: "New session",
          group: "Session",
          palette: true,
          run() {},
        },
        {
          id: "model.list",
          title: "Switch model",
          group: "Agent",
          palette: true,
          run() {},
        },
      ],
    }))
    onMount(() => dialog.replace(() => <CommandPaletteDialog />))
    return <text>{route.data.type === "settings" ? `ROUTE settings ${route.data.focus}` : "ROUTE other"}</text>
  }

  const app = await testRender(
    () => (
      <TestTuiContexts>
        <RouteProvider initialRoute={{ type: "home" }}>
          <ConfigProvider config={resolve(current, { terminalSuspend: true })} service={service}>
            <Keymap.Provider>
              <ThemeProvider source={emptyThemeSource}>
                <ToastProvider>
                  <DialogProvider>
                    <Fixture />
                    <DialogSheet />
                  </DialogProvider>
                </ToastProvider>
              </ThemeProvider>
            </Keymap.Provider>
          </ConfigProvider>
        </RouteProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 24, kittyKeyboard: true },
  )
  app.renderer.start()

  try {
    await app.waitForFrame((frame) => frame.includes("New session"))
    expect(app.captureCharFrame()).not.toContain("Animations")
    await app.waitFor(() => app.renderer.currentFocusedEditor instanceof InputRenderable)

    app.mockInput.pressArrow("down")
    for (const key of "animations") app.mockInput.pressKey(key)
    await app.waitForFrame((frame) => frame.includes("Settings · Appearance"))
    app.mockInput.pressEnter()
    await app.waitForFrame((frame) => frame.includes("ROUTE settings animations") && !frame.includes("New session"))
  } finally {
    app.renderer.destroy()
  }
})
