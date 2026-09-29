/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { mkdir, readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import { Schema } from "effect"
import { onMount } from "solid-js"
import { ConfigProvider, Info, resolve, type Interface } from "../../src/config"
import { Keymap } from "../../src/context/keymap"
import { ThemeProvider, useThemes, type ThemeSource } from "../../src/context/theme"
import { DialogThemeList } from "../../src/component/dialog-theme-list"
import { DialogProvider, DialogSheet, useDialog } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { supercodeV1 } from "../fixture/themes"
import { TestTuiContexts } from "../fixture/tui-environment"

const DARK_BG = "#000000"
const LIGHT_BG = "#ffffff"
const decode = Schema.decodeUnknownSync(Info)

type Themes = ReturnType<typeof useThemes>

function fileConfig(file: string) {
  const state = { writes: 0 }
  const read = async () => decode(JSON.parse(await readFile(file, "utf8")))
  const service: Interface = {
    get: read,
    async update(fn) {
      const draft = structuredClone(await read())
      fn(draft)
      await writeFile(file, JSON.stringify(draft))
      state.writes++
      return draft
    },
  }
  return { service, state }
}

async function mount(root: string, json: unknown, opts: { source?: ThemeSource; dialog?: boolean } = {}) {
  const file = path.join(root, "cli.json")
  const stateDir = path.join(root, "state")
  await mkdir(stateDir, { recursive: true })
  await writeFile(file, JSON.stringify(json))
  const cfg = fileConfig(file)
  const initial = resolve(await cfg.service.get(), { terminalSuspend: true, environment: {} })
  let themes: Themes | undefined

  function Probe() {
    themes = useThemes()
    const dialog = useDialog()
    onMount(() => {
      if (opts.dialog) dialog.replace(() => <DialogThemeList />)
    })
    return <text>{themes.mode()}</text>
  }

  const app = await testRender(
    () => (
      <TestTuiContexts directory={root} paths={{ home: root, state: stateDir, worktree: root }}>
        <ConfigProvider config={initial} service={cfg.service}>
          <Keymap.Provider>
            <ThemeProvider source={opts.source ?? emptyThemeSource}>
              <ToastProvider>
                <DialogProvider>
                  <Probe />
                  <DialogSheet />
                </DialogProvider>
              </ToastProvider>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 24, kittyKeyboard: true },
  )
  app.renderer.start()
  await app.waitFor(() => themes?.ready === true)
  if (opts.dialog) await app.waitForFrame((frame) => frame.includes("themes"))
  const current = () => {
    if (!themes) throw new Error("Theme provider is not mounted")
    return themes
  }
  const bg = () => hex(current().currentTokens().background.base.toInts())
  const saved = async () => JSON.parse(await readFile(file, "utf8"))
  return { app, current, bg, saved, writes: () => cfg.state.writes }
}

function hex(ints: readonly number[]) {
  return `#${ints
    .slice(0, 3)
    .map((x) => x.toString(16).padStart(2, "0"))
    .join("")}`
}

test("AE4: browsing to brightened then Esc restores dark without writing config", async () => {
  await using tmp = await tmpdir()
  const ui = await mount(tmp.path, { theme: { name: "darkened" } }, { dialog: true })
  try {
    expect(ui.bg()).toBe(DARK_BG)
    ui.app.mockInput.pressArrow("down")
    await ui.app.waitFor(() => ui.bg() === LIGHT_BG)
    expect(ui.current().mode()).toBe("light")
    expect(ui.current().selected).toBe("darkened")
    ui.app.mockInput.pressEscape()
    await ui.app.waitFor(() => ui.bg() === DARK_BG)
    expect(ui.current().mode()).toBe("dark")
    expect(ui.current().selected).toBe("darkened")
    await Bun.sleep(50)
    expect(ui.writes()).toBe(0)
    expect(await ui.saved()).toEqual({ theme: { name: "darkened" } })
  } finally {
    ui.app.renderer.destroy()
  }
})

test("filtering previews the first match without writing config", async () => {
  await using tmp = await tmpdir()
  const ui = await mount(tmp.path, { theme: { name: "darkened" } }, { dialog: true })
  try {
    await ui.app.mockInput.typeText("bright")
    await ui.app.waitFor(() => ui.bg() === LIGHT_BG)
    ui.app.mockInput.pressEscape()
    ui.app.mockInput.pressEscape()
    await ui.app.waitFor(() => ui.bg() === DARK_BG)
    await Bun.sleep(50)
    expect(ui.writes()).toBe(0)
  } finally {
    ui.app.renderer.destroy()
  }
})

test("preview then commit writes theme.name once", async () => {
  await using tmp = await tmpdir()
  const ui = await mount(tmp.path, { theme: { name: "darkened" } }, { dialog: true })
  try {
    ui.app.mockInput.pressArrow("down")
    await ui.app.waitFor(() => ui.bg() === LIGHT_BG)
    expect(ui.writes()).toBe(0)
    ui.app.mockInput.pressEnter()
    await ui.app.waitFor(() => ui.writes() === 1)
    await Bun.sleep(50)
    expect(ui.writes()).toBe(1)
    expect(await ui.saved()).toEqual({ theme: { name: "brightened" } })
    expect(ui.current().selected).toBe("brightened")
    expect(ui.bg()).toBe(LIGHT_BG)
  } finally {
    ui.app.renderer.destroy()
  }
})

test("preview(undefined) returns to the committed theme and set clears the preview", async () => {
  await using tmp = await tmpdir()
  const ui = await mount(tmp.path, { theme: { name: "darkened" } })
  try {
    ui.current().preview("brightened")
    await ui.app.waitFor(() => ui.bg() === LIGHT_BG)
    ui.current().preview(undefined)
    await ui.app.waitFor(() => ui.bg() === DARK_BG)
    ui.current().preview("brightened")
    expect(ui.current().set("darkened")).toBeTrue()
    await ui.app.waitFor(() => ui.writes() === 1)
    expect(ui.bg()).toBe(DARK_BG)
  } finally {
    ui.app.renderer.destroy()
  }
})

test("a cli.json with theme.mode loads and the mode is ignored", async () => {
  await using tmp = await tmpdir()
  expect(decode({ theme: { name: "darkened", mode: "light" } })).toEqual({ theme: { name: "darkened" } })
  const ui = await mount(tmp.path, { theme: { name: "darkened", mode: "light" } })
  try {
    expect(ui.current().mode()).toBe("dark")
    expect(ui.bg()).toBe(DARK_BG)
  } finally {
    ui.app.renderer.destroy()
  }
})

test("a saved name of a removed theme renders darkened", async () => {
  await using tmp = await tmpdir()
  const ui = await mount(tmp.path, { theme: { name: "tokyonight" } })
  try {
    expect(ui.current().mode()).toBe("dark")
    expect(ui.bg()).toBe(DARK_BG)
    expect(ui.writes()).toBe(0)
  } finally {
    ui.app.renderer.destroy()
  }
})

test("legacy supercode theme names render darkened and brightened", async () => {
  await using tmp = await tmpdir()
  const dark = await mount(tmp.path, { theme: { name: "supercode-dark" } })
  try {
    expect(dark.bg()).toBe(DARK_BG)
    expect(dark.current().selected).toBe("darkened")
  } finally {
    dark.app.renderer.destroy()
  }
  const light = await mount(tmp.path, { theme: { name: "supercode-light" } })
  try {
    expect(light.current().mode()).toBe("light")
    expect(light.bg()).toBe(LIGHT_BG)
    expect(light.current().selected).toBe("brightened")
    expect(light.writes()).toBe(0)
  } finally {
    light.app.renderer.destroy()
  }
})

test("a user theme with only a light mode renders light", async () => {
  await using tmp = await tmpdir()
  const lightOnly = structuredClone(supercodeV1)
  lightOnly.theme.background = "#eeeeee"
  lightOnly.theme.text = "#111111"
  const ui = await mount(
    tmp.path,
    { theme: { name: "light-only" } },
    { source: { discover: async () => ({ "light-only": lightOnly }) } },
  )
  try {
    await ui.app.waitFor(() => ui.bg() === "#eeeeee")
    expect(ui.current().mode()).toBe("light")
  } finally {
    ui.app.renderer.destroy()
  }
})
