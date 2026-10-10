/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import { mkdir, writeFile } from "node:fs/promises"
import path from "node:path"
import { ConfigProvider } from "../src/config"
import { ArgsProvider } from "../src/context/args"
import { AttentionProvider } from "../src/context/attention"
import { ClientProvider } from "../src/context/client"
import { DataProvider } from "../src/context/data"
import { Keymap } from "../src/context/keymap"
import { LocalProvider } from "../src/context/local"
import { LocationProvider } from "../src/context/location"
import { PanelProvider } from "../src/context/panel"
import { PermissionProvider } from "../src/context/permission"
import { RouteProvider } from "../src/context/route"
import { TuiAppProvider, TuiLifecycleProvider } from "../src/context/runtime"
import { SessionTabsProvider } from "../src/context/session-tabs"
import { StorageProvider } from "../src/context/storage"
import { ThemeProvider } from "../src/context/theme"
import { PluginRouteMissing } from "../src/component/plugin-route-missing"
import { PluginProvider } from "../src/plugin/context"
import { PluginRoute } from "../src/plugin/render"
import { DialogProvider } from "../src/ui/dialog"
import { ToastProvider } from "../src/ui/toast"
import { emptyThemeSource, tmpdir } from "./fixture/fixture"
import { createApi, createFetch } from "./fixture/tui-client"
import { TestTuiContexts } from "./fixture/tui-environment"
import { createTuiResolvedConfig } from "./fixture/tui-runtime"

// A plugin like the rooms plugin: external to the host, navigating to a builtin
// route by name only (the documented TuiRoutes contract).
const NAVIGATOR = `
import { Plugin, TuiRoutes } from "@supercode/plugin/tui"

export default Plugin.define({
  id: "example.navigator",
  setup(context) {
    context.ui.router.navigate({
      type: "plugin",
      name: TuiRoutes.conversations,
      data: { sessionID: "ses_example" },
    })
  },
})
`

// A plugin that claims the same route name as the host; its own namespace must win.
const OWNER = `
/** @jsxImportSource @opentui/solid */
import { Plugin, TuiRoutes } from "@supercode/plugin/tui"

export default Plugin.define({
  id: "example.owner",
  setup(context) {
    context.ui.router.register({
      name: TuiRoutes.conversations,
      render: () => <text>own conversations view</text>,
    })
    context.ui.router.navigate({ type: "plugin", name: TuiRoutes.conversations })
  },
})
`

const MISSING = `
import { Plugin } from "@supercode/plugin/tui"

export default Plugin.define({
  id: "example.missing",
  setup(context) {
    context.ui.router.navigate({ type: "plugin", name: "no-such-view" })
  },
})
`

async function renderPlugin(source: string, directory: string) {
  const plugins = path.join(directory, "plugins")
  const pluginDir = path.join(plugins, "example")
  await mkdir(pluginDir, { recursive: true })
  await writeFile(path.join(pluginDir, "tui.tsx"), source)

  const api = createApi(createFetch().fetch)
  const app = await testRender(
    () => (
      <TestTuiContexts paths={{ state: path.join(directory, "state") }}>
        <TuiAppProvider value={{ name: "test", version: "test", channel: "test" }}>
          <TuiLifecycleProvider value={{ add: () => () => {} }}>
            <StorageProvider>
              <ArgsProvider>
                <ConfigProvider config={createTuiResolvedConfig()}>
                  <Keymap.Provider>
                    <ToastProvider>
                      <RouteProvider initialRoute={{ type: "home" }}>
                        <ClientProvider api={api}>
                          <PermissionProvider>
                            <DataProvider directory={directory}>
                              <LocationProvider>
                                <SessionTabsProvider>
                                  <ThemeProvider source={emptyThemeSource}>
                                    <LocalProvider>
                                      <AttentionProvider>
                                        <PanelProvider>
                                          <DialogProvider>
                                            <PluginProvider
                                              packages={{ prepare: async () => ({ directory: "" }) }}
                                              directories={[plugins]}
                                            >
                                              <PluginRoute
                                                fallback={(id, name) => (
                                                  <PluginRouteMissing id={id} name={name} onHome={() => {}} />
                                                )}
                                              />
                                            </PluginProvider>
                                          </DialogProvider>
                                        </PanelProvider>
                                      </AttentionProvider>
                                    </LocalProvider>
                                  </ThemeProvider>
                                </SessionTabsProvider>
                              </LocationProvider>
                            </DataProvider>
                          </PermissionProvider>
                        </ClientProvider>
                      </RouteProvider>
                    </ToastProvider>
                  </Keymap.Provider>
                </ConfigProvider>
              </ArgsProvider>
            </StorageProvider>
          </TuiLifecycleProvider>
        </TuiAppProvider>
      </TestTuiContexts>
    ),
    { width: 100, height: 30, kittyKeyboard: true },
  )
  app.renderer.start()
  return app
}

test("an external plugin navigation resolves a builtin host route by name", async () => {
  await using tmp = await tmpdir()
  const app = await renderPlugin(NAVIGATOR, tmp.path)
  try {
    const frame = await app.waitForFrame((value) => value.includes("No conversations in this session yet."), {
      maxPasses: 400,
    })
    expect(frame).not.toContain("plugin route unavailable")
    expect(frame).not.toContain("example.navigator/conversations")
  } finally {
    app.renderer.destroy()
  }
})

test("an external plugin's own route wins over a builtin route with the same name", async () => {
  await using tmp = await tmpdir()
  const app = await renderPlugin(OWNER, tmp.path)
  try {
    const frame = await app.waitForFrame((value) => value.includes("own conversations view"), { maxPasses: 400 })
    expect(frame).not.toContain("No conversations in this session yet.")
    expect(frame).not.toContain("plugin route unavailable")
  } finally {
    app.renderer.destroy()
  }
})

test("a route no plugin provides falls back to the route-missing screen", async () => {
  await using tmp = await tmpdir()
  const app = await renderPlugin(MISSING, tmp.path)
  try {
    const frame = await app.waitForFrame((value) => value.includes("plugin route unavailable"), { maxPasses: 400 })
    expect(frame).toContain("example.missing/no-such-view")
    expect(frame).toContain("the plugin for this view is not installed, disabled, or failed to load")
    expect(frame).toContain("enter return home")
  } finally {
    app.renderer.destroy()
  }
})
