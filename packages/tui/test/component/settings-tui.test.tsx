/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { createSignal, Match, Switch } from "solid-js"
import { settings, settingID } from "../../src/component/dialog-config"
import { SettingsPage, TABS } from "../../src/component/settings/page"
import { entries } from "../../src/component/settings/registry-tui"
import { ConfigProvider, type Info } from "../../src/config"
import { ClientProvider } from "../../src/context/client"
import { DataProvider } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { RouteProvider, useRoute, type Route } from "../../src/context/route"
import { ThemeProvider, useThemes } from "../../src/context/theme"
import { DialogProvider } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createApi, createFetch, json } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

async function setup(opts: { focus?: string; info?: Info } = {}) {
  const tmp = await tmpdir()
  let info: Info = structuredClone(opts.info ?? {})
  const writes: unknown[] = []
  const api = createApi(
    createFetch(async (url) => {
      if (url.pathname === "/api/config") return json([])
      if (url.pathname === "/api/experimental/config/global") return json({})
    }).fetch,
  )
  const service = {
    get: async () => info,
    update: async (fn: (draft: Record<string, unknown>) => void) => {
      const draft = structuredClone(info) as Record<string, unknown>
      fn(draft)
      info = draft as Info
      writes.push(structuredClone(draft))
      return info
    },
  }

  function Home() {
    const [count, setCount] = createSignal(0)
    Keymap.createLayer(() => ({
      commands: [{ id: "session.new", title: "New session", run: () => void setCount(count() + 1) }],
    }))
    return <text>{`HOME ${count()}`}</text>
  }

  function Screen() {
    const route = useRoute()
    const themes = useThemes()
    return (
      <box flexGrow={1}>
        <text>{`mode:${themes.mode()}`}</text>
        <Switch>
          <Match when={route.data.type === "settings"}>
            <SettingsPage />
          </Match>
          <Match when={route.data.type === "home"}>
            <Home />
          </Match>
        </Switch>
      </box>
    )
  }

  const initial: Route = { type: "settings", focus: opts.focus, back: { type: "home" } }
  const app = await testRender(
    () => (
      <TestTuiContexts directory={tmp.path} paths={{ state: tmp.path }}>
        <ConfigProvider config={createTuiResolvedConfig(opts.info ?? {})} service={service}>
          <RouteProvider initialRoute={initial}>
            <ClientProvider api={api}>
              <DataProvider directory={tmp.path}>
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
    { width: 120, height: 34, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitForFrame((frame) => frame.includes("type to search"))
  await Bun.sleep(5)
  return {
    ...app,
    writes,
    line: (text: string) =>
      app
        .captureCharFrame()
        .split("\n")
        .find((l) => l.includes(text)) ?? "",
    until: (fn: (frame: string) => boolean) => app.waitForFrame(fn),
    async [Symbol.asyncDispose]() {
      app.renderer.destroy()
      await tmp[Symbol.asyncDispose]()
    },
  }
}

test("every modal setting is in the General or Appearance tab with the same cli.json path", () => {
  expect(settings).toHaveLength(34)
  expect(entries.map((s) => s.id).toSorted()).toEqual(settings.map(settingID).toSorted())
  for (const s of entries) {
    expect(["general", "appearance"]).toContain(s.tab)
    const old = settings.find((x) => settingID(x) === s.id)
    expect(s.default).toEqual(old?.default)
  }
  const tabs = TABS.filter((t) => t.id === "general" || t.id === "appearance")
  expect(tabs.flatMap((t) => ("entries" in t ? t.entries.map((s) => s.id) : [])).toSorted()).toEqual(
    settings.map(settingID).toSorted(),
  )
})

test("each ported setting is found by searching its label", async () => {
  await using app = await setup()
  for (const s of entries) {
    await app.mockInput.typeText(s.label)
    await app.until(
      (f) => f.includes("enter jump") && f.split("\n").some((l) => !l.includes("›") && l.includes(s.label)),
    )
    app.mockInput.pressEscape()
    await app.until((f) => !f.includes("enter jump"))
  }
})

test("scroll speed steps with right and clamps to its max", async () => {
  await using app = await setup({ focus: "scroll.speed", info: { scroll: { speed: 9.75 } } })
  await app.until(() => app.line("▸ Scroll speed").includes("9.75"))
  app.mockInput.pressArrow("right")
  await app.until(() => app.line("Scroll speed").includes("10.00"))
  app.mockInput.pressArrow("right")
  await app.renderOnce()
  await Bun.sleep(20)
  expect(app.writes).toEqual([{ scroll: { speed: 10 } }])
})

test("theme sub-list previews on highlight and commits on Enter", async () => {
  await using app = await setup({ focus: "theme.name" })
  expect(app.line("▸ Theme")).toContain("Supercode Dark")
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Supercode Light") && f.includes("mode:dark"))
  app.mockInput.pressArrow("down")
  await app.until((f) => f.includes("mode:light") && app.line("Supercode Light").includes("▸"))
  expect(app.writes).toEqual([])
  app.mockInput.pressEnter()
  await app.until(() => app.line("▸ Theme").includes("Supercode Light"))
  expect(app.writes).toEqual([{ theme: { name: "supercode-light" } }])
  expect(app.captureCharFrame()).toContain("mode:light")
})

test("AE4: Esc in the theme list restores the previous theme without writing", async () => {
  await using app = await setup({ focus: "theme.name" })
  app.mockInput.pressEnter()
  await app.until((f) => f.includes("Supercode Light"))
  app.mockInput.pressArrow("down")
  await app.until((f) => f.includes("mode:light"))
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("mode:dark") && app.line("▸ Theme").includes("Supercode Dark"))
  expect(app.writes).toEqual([])
})

test("rebinding session.new to ctrl+t writes the override and the new key opens a session", async () => {
  await using app = await setup({ focus: "keybinds.session.new" })
  await app.until((f) => f.includes("[Keys]") && app.line("▸ session.new").includes("<leader>n"))
  app.mockInput.pressEnter()
  await app.until(() => app.line("session.new").includes("press a key"))
  app.mockInput.pressKey("t", { ctrl: true })
  await app.until(() => app.line("session.new").includes("ctrl+t") && app.line("session.new").includes("●"))
  expect(app.writes).toEqual([{ keybinds: { "session.new": "ctrl+t" } }])
  app.mockInput.pressEscape()
  await app.until((f) => f.includes("HOME 0"))
  app.mockInput.pressKey("t", { ctrl: true })
  await app.until((f) => f.includes("HOME 1"))
})

test("a key already bound elsewhere shows a warning on the row", async () => {
  await using app = await setup({ focus: "keybinds.session.new" })
  await app.until((f) => f.includes("[Keys]"))
  app.mockInput.pressEnter()
  await app.until(() => app.line("session.new").includes("press a key"))
  app.mockInput.pressKey("p", { ctrl: true })
  await app.until(() => app.line("session.new").includes("also bound to command.palette.show"))
})

test("Esc while capturing cancels without writing", async () => {
  await using app = await setup({ focus: "keybinds.session.new" })
  await app.until((f) => f.includes("[Keys]"))
  app.mockInput.pressEnter()
  await app.until(() => app.line("session.new").includes("press a key"))
  app.mockInput.pressEscape()
  await app.until(() => app.line("session.new").includes("<leader>n"))
  expect(app.captureCharFrame()).toContain("[Keys]")
  expect(app.writes).toEqual([])
})

test("Backspace on a rebound command removes the override", async () => {
  await using app = await setup({ focus: "keybinds.session.new", info: { keybinds: { "session.new": "ctrl+t" } } })
  await app.until(() => app.line("▸ session.new").includes("ctrl+t"))
  app.mockInput.pressBackspace()
  await app.until(() => app.line("session.new").includes("<leader>n") && !app.line("session.new").includes("●"))
  expect(app.writes).toEqual([{}])
})
