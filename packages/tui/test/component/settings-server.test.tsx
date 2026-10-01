/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { markSelected } from "../fixture/selection"
import type { JsonValue } from "@supercode/client"
import { expect, test } from "bun:test"
import { Match, Switch } from "solid-js"
import { ConfigProvider, type Info } from "../../src/config"
import { searchable, SettingsPage } from "../../src/component/settings/page"
import { ClientProvider } from "../../src/context/client"
import { DataProvider } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { RouteProvider, useRoute, type Route } from "../../src/context/route"
import { ThemeProvider } from "../../src/context/theme"
import { DialogProvider } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createApi, createFetch, json } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const model = (id: string, name: string) => ({
  id,
  providerID: "acme",
  name,
  api: { type: "native" },
  capabilities: { tools: false, input: [], output: [] },
  cost: [],
  limit: { context: 1, output: 1 },
  request: { headers: {}, body: {} },
  status: "active",
  time: { released: 0 },
  variants: [],
})

type Options = { global?: { [key: string]: JsonValue }; focus?: string }

async function setup(opts: Options = {}) {
  const temporary = await tmpdir()
  const info: Info = {}
  const patches: Record<string, unknown>[] = []
  const global = { ...opts.global }
  const api = createApi(
    createFetch(async (url, req) => {
      if (url.pathname === "/api/model")
        return json({
          location: { directory: temporary.path, project: { id: "proj_test", directory: temporary.path } },
          data: [model("alpha", "Alpha"), model("beta", "Beta")],
        })
      if (url.pathname === "/api/experimental/config/global") return json(global)
      if (url.pathname === "/api/experimental/config" && req.method === "PATCH") {
        const body = (await req.json()) as Record<string, unknown>
        patches.push(body)
        Object.assign(global, body)
        return new Response(null, { status: 204 })
      }
    }).fetch,
  )
  const service = { get: async () => info, update: async () => info }
  let route!: ReturnType<typeof useRoute>

  function Screen() {
    route = useRoute()
    return (
      <Switch>
        <Match when={route.data.type === "settings"}>
          <SettingsPage />
        </Match>
        <Match when={route.data.type === "home"}>
          <text>HOME ROUTE</text>
        </Match>
      </Switch>
    )
  }

  const initial: Route = { type: "settings", focus: opts.focus, back: { type: "home" } }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={temporary.path} paths={{ state: temporary.path }}>
        <ConfigProvider config={createTuiResolvedConfig({})} service={service}>
          <RouteProvider initialRoute={initial}>
            <ClientProvider api={api}>
              <DataProvider directory={temporary.path}>
                <ThemeProvider source={emptyThemeSource}>
                  <Keymap.Provider>
                    <ToastProvider>
                      <DialogProvider>
                        <Screen />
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
    { width: 100, height: 30, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitForFrame((frame) => frame.includes("type to search"))
  await Bun.sleep(5)
  return {
    ...app,
    patches,
    line: (text: string) =>
      markSelected(app.captureSpans())
        .split("\n")
        .find((l) => l.includes(text)) ?? "",
    until: (fn: (frame: string) => boolean) => app.waitForFrame(() => fn(markSelected(app.captureSpans()))),
    async reopen(focus: string) {
      route.navigate({ type: "home" })
      await app.waitForFrame((f) => f.includes("HOME ROUTE"))
      route.navigate({ type: "settings", focus, back: { type: "home" } })
      await app.waitForFrame((f) => f.includes("type to search"))
      await Bun.sleep(5)
    },
    async [Symbol.asyncDispose]() {
      app.renderer.destroy()
      await temporary[Symbol.asyncDispose]()
    },
  }
}

test("no row edits a permission mode", () => {
  const ids = searchable().map((e) => e.id)
  expect(ids.filter((id) => id.startsWith("permission_mode"))).toEqual([])
  for (const id of ["model", "model_tiers.fast", "goal.auto_continue", "compaction.keep.tokens", "workflow.verify"])
    expect(ids).toContain(id)
})

test("picking a default model writes provider/id and the row shows it", async () => {
  await using app = await setup({ focus: "model" })
  expect(app.captureCharFrame()).toContain("Default model")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("acme/alpha") && f.includes("acme/beta"))
  app.mockInput.pressArrow("down")
  app.mockInput.pressArrow("down")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 1)
  expect(app.patches).toEqual([{ model: "acme/beta" }])
  await app.reopen("model")
  await app.until(() => app.line("Default model").includes("acme/beta"))
})

test("setting the fast tier sends model_tiers.fast only, and unset sends null", async () => {
  await using app = await setup({ focus: "model_tiers.fast" })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("acme/alpha"))
  app.mockInput.pressArrow("down")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 1)
  expect(app.patches).toEqual([{ model_tiers: { fast: "acme/alpha" } }])
  await app.reopen("model_tiers.fast")
  await app.until(() => app.line("Fast tier").includes("acme/alpha"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("acme/beta"))
  app.mockInput.pressArrow("up")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 2)
  expect(app.patches[1]).toEqual({ model_tiers: { fast: null } })
})

test("adding, reordering and removing a verify command sends the full list each time", async () => {
  await using app = await setup({ focus: "workflow.verify" })
  expect(app.captureCharFrame()).toContain("Verify commands")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Add command"))
  app.mockInput.pressKey("a")
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  await app.mockInput.typeText("bun test")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 1)
  expect(app.patches[0]).toEqual({ workflow: { verify: ["bun test"] } })
  await app.until((f) => !f.includes("enter save") && !f.includes("saving"))
  app.mockInput.pressKey("a")
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  await app.mockInput.typeText("bun lint")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 2)
  expect(app.patches[1]).toEqual({ workflow: { verify: ["bun test", "bun lint"] } })
  await app.until((f) => !f.includes("enter save") && app.line("bun lint").includes("▸"))
  app.mockInput.pressArrow("up", { shift: true })
  await app.until(() => app.patches.length === 3)
  expect(app.patches[2]).toEqual({ workflow: { verify: ["bun lint", "bun test"] } })
  await app.until(() => !app.captureCharFrame().includes("saving") && app.line("bun lint").includes("▸"))
  app.mockInput.pressKey("d")
  await app.until(() => app.patches.length === 4)
  expect(app.patches[3]).toEqual({ workflow: { verify: ["bun test"] } })
  await app.until((f) => !f.includes("bun lint"))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("Verify commands") && !f.includes("Add command"))
  await app.reopen("workflow.verify")
  await app.until(() => app.line("Verify commands").includes("bun test"))
})

test("editing a verify command replaces it in place", async () => {
  await using app = await setup({ focus: "workflow.verify", global: { workflow: { verify: ["a", "b"] } } })
  await app.until(() => app.line("Verify commands").includes("a, b"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Add command"))
  app.mockInput.pressArrow("down")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  await app.mockInput.typeText("c")
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 1)
  expect(app.patches).toEqual([{ workflow: { verify: ["a", "bc"] } }])
})

test("max_parallel rejects 0 inline without calling the server", async () => {
  await using app = await setup({ focus: "workflow.max_parallel" })
  expect(app.line("Max parallel")).toContain("3")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  app.mockInput.pressBackspace()
  await app.mockInput.typeText("0")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Max parallel").includes("Enter a number from 1"))
  expect(app.patches).toEqual([])
})

test("agent rows write goal, compaction and subagent leaves", async () => {
  await using app = await setup({ focus: "goal.auto_continue" })
  expect(app.captureCharFrame()).toContain("Auto-continue")
  // Auto-continue is on by default, so flipping it turns it off.
  app.mockInput.pressEnter()
  await app.until(() => app.patches.length === 1)
  expect(app.patches[0]).toEqual({ goal: { auto_continue: false } })
  await app.until(() => app.line("Auto-continue").includes("off") && !app.line("Auto-continue").includes("saving"))
  await app.reopen("experimental.subagent_depth")
  app.mockInput.pressArrow("right")
  await app.until(() => app.patches.length === 2)
  expect(app.patches[1]).toEqual({ experimental: { subagent_depth: 4 } })
})
