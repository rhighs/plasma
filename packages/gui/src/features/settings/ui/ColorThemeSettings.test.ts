// @vitest-environment happy-dom
import type { ThemeEntry, ThemeList } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => path,
  invoke: vi.fn().mockResolvedValue(undefined),
}))

import { applyThemePreference } from "../model/appearance"
import { loadColorThemeId, restoreColorTheme } from "../model/colorTheme"
import { ColorThemeSettings } from "./ColorThemeSettings"

const night: ThemeEntry = {
  id: "night",
  source: "config",
  modes: ["dark"],
  colors: { dark: { "background.action.primary.base": "#ff8800" } },
  issues: ["dark: text.base on background.base has contrast 1.20, below 4.5"],
}
const list: ThemeList = {
  themes: [night],
  invalid: [{ id: "broken", source: "config", message: "broken.json is not valid JSON" }],
}

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  localStorage.clear()
  restoreColorTheme(null)
  document.documentElement.removeAttribute("style")
  applyThemePreference("dark")
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const button = (text: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent?.includes(text)) as HTMLButtonElement

const accent = () => document.documentElement.style.getPropertyValue("--color-accent")

const mount = (themes: () => Promise<ThemeList>, state: "connected" | "unavailable" = "connected") =>
  act(async () => root.render(createElement(ColorThemeSettings, { transport: { connect: async () => state, themes } })))

describe("ColorThemeSettings", () => {
  it("previews on select, keeps on Apply and reverts otherwise", async () => {
    await mount(async () => list)
    expect(host.textContent).toContain("broken was skipped: broken.json is not valid JSON")
    expect(host.textContent).toContain("Low contrast")
    expect(button("Apply").disabled).toBe(true)

    await act(async () => button("night").click())
    expect(accent()).toBe("#ff8800")
    expect(loadColorThemeId()).toBeNull()
    expect(button("Apply").disabled).toBe(false)

    await act(async () => button("Revert").click())
    expect(accent()).toBe("")
    expect(button("Default").getAttribute("aria-checked")).toBe("true")

    await act(async () => button("night").click())
    await act(async () => button("Apply").click())
    expect(loadColorThemeId()).toBe("night")
    expect(button("Apply").disabled).toBe(true)
  })

  it("drops an unapplied preview when the page closes", async () => {
    await mount(async () => list)
    await act(async () => button("night").click())
    expect(accent()).toBe("#ff8800")
    act(() => root.unmount())
    expect(accent()).toBe("")
    root = createRoot(host)
  })

  it("explains an unreachable server and still offers the default", async () => {
    await mount(async () => list, "unavailable")
    expect(host.textContent).toContain("Themes unavailable")
    expect(button("Default")).toBeTruthy()
    expect(button("night")).toBeUndefined()
  })
})
