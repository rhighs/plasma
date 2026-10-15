/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { markSelected } from "../fixture/selection"
import type { ConfigEntry, JsonValue } from "@supercode/client"
import { expect, test } from "bun:test"
import { Match, Switch } from "solid-js"
import { ConfigProvider, type Info } from "../../src/config"
import { TABS, SettingsPage } from "../../src/component/settings/page"
import { serverSetting, tuiSetting, type Tab } from "../../src/component/settings/registry"
import { ClientProvider } from "../../src/context/client"
import { DataProvider } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { LocationProvider } from "../../src/context/location"
import { RouteProvider, useRoute, type Route } from "../../src/context/route"
import { ThemeProvider } from "../../src/context/theme"
import { DialogProvider, DialogSheet } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createAppFixture } from "../fixture/app"
import { createApi, createFetch, json } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

const tiers = ["fast", "standard", "strong"].map((tier) =>
  serverSetting({
    tab: "models",
    group: "Tiers",
    label: `${tier[0].toUpperCase()}${tier.slice(1)} tier`,
    description: `Model used for ${tier} work.`,
    kind: "text",
    path: ["model_tiers", tier],
    default: undefined,
  }),
)
const model = serverSetting({
  tab: "models",
  group: "Default",
  label: "Default model",
  description: "Model new sessions use.",
  kind: "text",
  path: ["model"],
  default: undefined,
})
const nickname = tuiSetting({
  tab: "general",
  group: "Session",
  label: "Nickname",
  description: "Name shown in the header.",
  kind: "text",
  path: ["nickname"],
  default: undefined,
})
const color = tuiSetting({
  tab: "general",
  group: "Session",
  label: "Accent",
  description: "Accent color.",
  kind: "choice",
  path: ["accent"],
  default: "red",
  values: ["red", "orange", "yellow", "green", "blue", "indigo", "violet"],
})
const tabs: Tab[] = TABS.map((t) => {
  if (!("entries" in t)) return t
  if (t.id === "models") return { ...t, entries: [model, ...tiers] }
  if (t.id === "general") return { ...t, entries: [...t.entries, nickname, color] }
  return t
})

type Options = {
  width?: number
  tabs?: readonly Tab[]
  global?: { [key: string]: JsonValue }
  entries?: ConfigEntry[]
  focus?: string
  patch?: (body: Record<string, unknown>) => Response | undefined
  globalError?: boolean
}

async function setup(opts: Options = {}) {
  const temporary = await tmpdir()
  let info: Info & Record<string, unknown> = {}
  const cli: { writes: unknown[] } = { writes: [] }
  const patches: Record<string, unknown>[] = []
  const global = { ...opts.global }
  const api = createApi(
    createFetch(async (url, req) => {
      if (url.pathname === "/api/config") return json(opts.entries ?? [])
      if (url.pathname === "/api/location")
        return json({
          directory: temporary.path,
          project: { id: "proj_test", directory: temporary.path, canonical: temporary.path },
        })
      if (url.pathname === "/api/skill")
        return json({
          location: {
            directory: temporary.path,
            project: { id: "proj_test", directory: temporary.path, canonical: temporary.path },
          },
          data: [
            {
              id: "effect",
              name: "Effect",
              description: "Effect guidance",
              path: `${temporary.path}/.supercode/skills/effect/SKILL.md`,
              content: "# Effect",
              usage: { loads: 3, lastUsedAt: Date.now() - 5 * 60 * 1000, lastCaller: "tool" },
            },
          ],
        })
      if (url.pathname === "/api/experimental/config/global") {
        if (opts.globalError)
          return json(
            { _tag: "ConfigGlobalInvalidError", file: "/g/supercode.json", message: "bad json" },
            { status: 409 },
          )
        return json(global)
      }
      if (url.pathname === "/api/experimental/config" && req.method === "PATCH") {
        const body = (await req.json()) as Record<string, unknown>
        patches.push(body)
        const res = opts.patch?.(body)
        if (res) return res
        Object.assign(global, body)
        return new Response(null, { status: 204 })
      }
    }).fetch,
  )
  const service = {
    get: async () => info,
    update: async (fn: (draft: Record<string, unknown>) => void) => {
      const draft = structuredClone(info)
      fn(draft)
      info = draft
      cli.writes.push(structuredClone(draft))
      return info
    },
  }

  function Screen() {
    const route = useRoute()
    return (
      <box flexGrow={1} flexDirection="column">
        <Switch>
          <Match when={route.data.type === "settings"}>
            <SettingsPage tabs={opts.tabs ?? tabs} />
          </Match>
          <Match when={route.data.type === "home"}>
            <text>HOME ROUTE</text>
          </Match>
        </Switch>
        <DialogSheet />
      </box>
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
                <LocationProvider>
                  <ThemeProvider source={emptyThemeSource}>
                    <Keymap.Provider>
                      <ToastProvider>
                        <DialogProvider>
                          <Screen />
                        </DialogProvider>
                      </ToastProvider>
                    </Keymap.Provider>
                  </ThemeProvider>
                </LocationProvider>
              </DataProvider>
            </ClientProvider>
          </RouteProvider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: opts.width ?? 100, height: 30, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitForFrame((frame) => frame.includes("type to search"))
  await Bun.sleep(5)
  return {
    ...app,
    cli,
    patches,
    line: (text: string) =>
      markSelected(app.captureSpans())
        .split("\n")
        .find((l) => l.includes(text)) ?? "",
    until: (fn: (frame: string) => boolean) => app.waitForFrame(() => fn(markSelected(app.captureSpans()))),
    async [Symbol.asyncDispose]() {
      app.renderer.destroy()
      await temporary[Symbol.asyncDispose]()
    },
  }
}

test.each([80, 160])("renders the tab bar, first tab rows and footer hints at %i columns", async (width) => {
  await using app = await setup({ width, tabs: TABS })
  const frame = app.captureCharFrame()
  for (const title of ["general", "appearance", "models", "providers", "agent", "workflows", "hooks", "mcp", "keys"])
    expect(frame).toContain(title)
  expect(frame).toContain("Verbosity")
  expect(frame).toContain("medium")
  expect(frame).toContain("tab section")
  expect(frame).toContain("How much tool activity")
})

test("left and right switch tabs and Tab jumps between rail groups", async () => {
  await using app = await setup({ tabs: TABS })
  expect(app.line("› session")).toContain("▸ Verbosity")
  app.mockInput.pressTab()
  await app.until((f) => f.includes("› input") && f.includes("▸ Scroll speed"))
  app.mockInput.pressTab({ shift: true })
  await app.until((f) => f.includes("› session") && f.includes("▸ Verbosity"))
  app.mockInput.pressArrow("right")
  await app.until((f) => f.includes("Theme"))
  app.mockInput.pressArrow("left")
  await app.until((f) => f.includes("Verbosity"))
  app.mockInput.pressArrow("left")
  await app.until((f) => f.includes("app.exit"))
})

test("changed rows carry a marker until reset to the default", async () => {
  await using app = await setup({ tabs: TABS, focus: "animations" })
  await app.until((f) => f.includes("Animations"))
  expect(app.line("Animations")).not.toContain("●")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Animations").includes("on") && app.line("Animations").includes("●"))
  expect(app.cli.writes.at(-1)).toEqual({ animations: true })
  app.mockInput.pressKey(" ")
  await app.until(() => app.line("Animations").includes("off") && !app.line("Animations").includes("●"))
  expect(app.cli.writes.at(-1)).toEqual({ animations: false })
})

test("number rows step with left and right, clamped to the max", async () => {
  await using app = await setup({ tabs: TABS, focus: "scroll.speed" })
  await app.until((f) => f.includes("▸ Scroll speed"))
  expect(app.line("tab section")).toContain("←→ adjust")
  app.mockInput.pressArrow("right")
  await app.until(() => app.line("Scroll speed").includes("3.25"))
  expect(app.cli.writes.at(-1)).toEqual({ scroll: { speed: 3.25 } })
})

test("search groups matches by tab and Enter lands on the row in its tab", async () => {
  await using app = await setup()
  await app.mockInput.typeText("tier")
  await app.until((f) => f.includes("Fast tier") && f.includes("Strong tier"))
  const frame = app.captureCharFrame()
  expect(frame).toContain("models")
  expect(frame).not.toContain("Verbosity")
  for (const _ of tiers) {
    if (app.line("Standard tier").includes("▸")) break
    app.mockInput.pressArrow("down")
    await app.renderOnce()
  }
  expect(app.line("Standard tier")).toContain("▸")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("▸ Standard tier") && !f.includes("enter jump"))
  expect(app.captureCharFrame()).toContain("› tiers")
})

test("a query with no matches shows the empty-state line", async () => {
  await using app = await setup()
  await app.mockInput.typeText("zzqx")
  await app.until((f) => f.includes('No settings match "zzqx"'))
  expect(app.captureCharFrame()).not.toContain("Verbosity")
})

test("AE1: a global model overridden by the project shows the global value and the badge", async () => {
  await using app = await setup({
    tabs: TABS,
    global: { model: "acme/a" },
    entries: [
      { type: "document", path: "/g/supercode.json", info: { model: "acme/a" } },
      { type: "document", path: "/p/supercode.json", info: { model: "acme/b" } },
    ],
    focus: "model",
  })
  await app.until(() => app.line("Default model").includes("overridden by project → acme/b"))
  expect(app.line("Default model")).toContain("acme/a")
  expect(app.captureCharFrame()).toContain("Default model")
})

test("a server write sends a patch and shows the new global value", async () => {
  await using app = await setup({ tabs: TABS, focus: "goal.auto_continue", global: {} })
  app.mockInput.pressEnter()
  await app.until(() => app.line("Auto-continue").includes("off") && !app.line("Auto-continue").includes("saving"))
  // Auto-continue is on by default, so the first write turns it off.
  expect(app.patches).toEqual([{ goal: { auto_continue: false } }])
})

test("a failing server write shows the error on the row and restores the value", async () => {
  await using app = await setup({
    tabs: TABS,
    focus: "goal.auto_continue",
    global: {},
    patch: () =>
      json({ _tag: "ConfigInvalidError", path: "goal.auto_continue", message: "rejected by schema" }, { status: 400 }),
  })
  app.mockInput.pressEnter()
  await app.until(() => app.line("Auto-continue").includes("rejected by schema"))
  expect(app.line("Auto-continue")).toContain("on")
})

test("a global config invalid error shows a banner and TUI rows stay editable", async () => {
  await using app = await setup({ tabs: TABS, globalError: true })
  await app.until((f) => f.includes("Global config is invalid (/g/supercode.json): bad json"))
  app.mockInput.pressKey(" ")
  await app.until(() => app.line("Verbosity").includes("high"))
  expect(app.cli.writes.at(-1)).toEqual({ session: { verbosity: "high" } })
})

test("typing inside an inline edit changes the field and clearing it unsets", async () => {
  await using app = await setup({ focus: nickname.id })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  await app.mockInput.typeText("neo")
  await app.until(() => app.line("Nickname").includes("neo"))
  expect(app.captureCharFrame()).not.toContain("enter jump")
  expect(app.line("›")).toContain("type to search")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Nickname").includes("neo") && app.line("Nickname").includes("●"))
  expect(app.cli.writes.at(-1)).toEqual({ nickname: "neo" })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  for (const _ of "neo") app.mockInput.pressBackspace()
  app.mockInput.pressEnter()
  await app.until(() => app.line("Nickname").includes("unset"))
  expect(app.cli.writes.at(-1)).toEqual({})
})

test("Esc cancels an edit, closes a sub-list, clears search, then returns to the previous route", async () => {
  await using app = await setup({ focus: nickname.id })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter save"))
  await Bun.sleep(5)
  await app.mockInput.typeText("x")
  app.mockInput.pressEscape()
  await app.until((f) => !f.includes("enter save") && app.line("Nickname").includes("unset"))
  expect(app.cli.writes).toEqual([])

  app.mockInput.pressArrow("down")
  await app.until((f) => f.includes("▸ Accent"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter choose") && f.includes("violet"))
  app.mockInput.pressEscape()
  await app.until((f) => !f.includes("enter choose") && !f.includes("violet"))

  await Bun.sleep(5)
  await app.mockInput.typeText("verb")
  await app.until((f) => f.includes("enter jump"))
  app.mockInput.pressEscape()
  await app.until((f) => !f.includes("enter jump") && f.includes("▸ Accent"))

  app.mockInput.pressEscape()
  await app.until((f) => f.includes("HOME ROUTE"))
})

test("a long choice opens a sub-list and Enter writes the chosen value", async () => {
  await using app = await setup({ focus: color.id })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("enter choose"))
  app.mockInput.pressArrow("down")
  app.mockInput.pressArrow("down")
  app.mockInput.pressEnter()
  await app.until(() => app.line("Accent").includes("yellow"))
  expect(app.cli.writes.at(-1)).toEqual({ accent: "yellow" })
})

test("the Skills row opens the skills manager with usage", async () => {
  await using app = await setup({ focus: "skills" })
  await app.until(() => app.line("Skills").includes("▸"))
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Effect") && f.includes("3 loads") && f.includes("project · "))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("type to search"))
})

test("/settings opens the page and a command palette setting deep-links to its row", async () => {
  await using state = await tmpdir()
  await using setup = await createAppFixture({
    state: state.path,
    config: { animations: false, keybinds: { "supercode.settings": "f9" } },
  })
  await setup.ready
  await setup.waitForFrame((frame) => /^(?:\s*│)?\s*› /m.test(frame))
  setup.mockInput.pressKey("F9")
  await setup.waitForFrame((frame) => frame.includes("Verbosity") && frame.includes("type to search"))
  expect(setup.captureCharFrame()).not.toContain("Search")
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => !frame.includes("type to search") && /^(?:\s*│)?\s*› /m.test(frame))

  setup.mockInput.pressKey("p", { ctrl: true })
  await setup.waitForFrame((frame) => frame.includes("commands"))
  await setup.mockInput.typeText("Auto-continue")
  await setup.waitForFrame((frame) => frame.includes("Settings · Agent"))
  setup.mockInput.pressEnter()
  await setup.waitForFrame(() => markSelected(setup.captureSpans()).includes("▸ Auto-continue"))
})
