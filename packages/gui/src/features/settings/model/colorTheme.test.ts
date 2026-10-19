// @vitest-environment happy-dom
import type { ThemeEntry, ThemeList } from "@supercode/client"
import { beforeEach, describe, expect, it, vi } from "vitest"

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => path,
  invoke: vi.fn().mockResolvedValue(undefined),
}))

import {
  applyThemePreference,
  commitColorThemeEntry,
  initAppearance,
  previewColorThemeEntry,
  revertColorTheme,
} from "./appearance"
import {
  colorThemeVars,
  committedColorTheme,
  loadCachedColorTheme,
  loadColorThemeId,
  restoreColorTheme,
} from "./colorTheme"
import { syncColorTheme } from "./colorThemeSync"

const dark: ThemeEntry = {
  id: "night",
  source: "config",
  modes: ["dark"],
  colors: {
    dark: {
      "background.base": "#101820",
      "text.base": "#eeeeee",
      "background.action.primary.base": "#ff8800",
      "syntax.keyword": "#ff00ff",
      "markdown.link": "not-a-color",
    },
  },
  issues: [],
}

const both: ThemeEntry = {
  id: "duo",
  source: "extension",
  extension: "acme.pack",
  modes: ["light", "dark"],
  colors: {
    light: { "background.base": "#fafafa", "text.base": "#111111" },
    dark: { "background.base": "#111111", "text.base": "#fafafa" },
  },
  issues: [],
}

const root = () => document.documentElement

const transport = (list: ThemeList | "offline") => ({
  connect: () => Promise.resolve(list === "offline" ? ("unavailable" as const) : ("connected" as const)),
  themes: () => Promise.resolve(list === "offline" ? { themes: [], invalid: [] } : list),
})

beforeEach(() => {
  localStorage.clear()
  restoreColorTheme(null)
  root().removeAttribute("style")
  root().classList.remove("theme-light")
  applyThemePreference("dark")
})

describe("color theme", () => {
  it("maps semantic tokens to CSS variables and ignores missing or invalid ones", () => {
    expect(colorThemeVars(dark, "dark")).toEqual({
      "--color-background-base": "#101820",
      "--color-content": "#eeeeee",
      "--color-accent": "#ff8800",
      "--syntax-keyword": "#ff00ff",
    })
    expect(colorThemeVars(dark, "light")).toEqual({})
  })

  it("previews without persisting and reverts to the committed theme", () => {
    commitColorThemeEntry(both)
    previewColorThemeEntry(dark)
    expect(root().style.getPropertyValue("--color-accent")).toBe("#ff8800")
    expect(loadColorThemeId()).toBe("duo")
    revertColorTheme()
    expect(root().style.getPropertyValue("--color-accent")).toBe("")
    expect(root().style.getPropertyValue("--color-background-base")).toBe("#111111")
  })

  it("persists the id and a cache that a fresh start restores before any server answer", () => {
    commitColorThemeEntry(dark)
    expect(loadColorThemeId()).toBe("night")
    expect(loadCachedColorTheme()?.id).toBe("night")
    restoreColorTheme(null)
    root().removeAttribute("style")
    initAppearance()
    expect(root().style.getPropertyValue("--color-background-base")).toBe("#101820")
    expect(committedColorTheme()?.id).toBe("night")
  })

  it("forces the mode a theme supports when the preference asks for another", () => {
    commitColorThemeEntry(dark)
    expect(applyThemePreference("light")).toBe("dark")
    expect(root().classList.contains("theme-light")).toBe(false)
    expect(root().style.getPropertyValue("--color-content")).toBe("#eeeeee")
    commitColorThemeEntry(both)
    expect(applyThemePreference("light")).toBe("light")
    expect(root().style.getPropertyValue("--color-content")).toBe("#111111")
  })

  it("clears every override when committing the default", () => {
    commitColorThemeEntry(dark)
    commitColorThemeEntry(null)
    expect(root().style.getPropertyValue("--color-accent")).toBe("")
    expect(loadColorThemeId()).toBeNull()
    expect(loadCachedColorTheme()).toBeNull()
  })
})

describe("color theme sync", () => {
  it("keeps the cached theme while the server is unreachable", async () => {
    commitColorThemeEntry(dark)
    expect(await syncColorTheme(transport("offline"))).toBe("offline")
    expect(loadColorThemeId()).toBe("night")
    expect(root().style.getPropertyValue("--color-accent")).toBe("#ff8800")
  })

  it("refreshes a theme the server changed", async () => {
    commitColorThemeEntry(dark)
    const next: ThemeEntry = {
      ...dark,
      colors: { dark: { ...dark.colors.dark, "background.action.primary.base": "#00ff00" } },
    }
    expect(await syncColorTheme(transport({ themes: [next], invalid: [] }))).toBe("updated")
    expect(root().style.getPropertyValue("--color-accent")).toBe("#00ff00")
    expect(await syncColorTheme(transport({ themes: [next], invalid: [] }))).toBe("unchanged")
  })

  it("falls back to the default when the server no longer has the theme", async () => {
    commitColorThemeEntry(dark)
    expect(await syncColorTheme(transport({ themes: [both], invalid: [] }))).toBe("removed")
    expect(loadColorThemeId()).toBeNull()
    expect(root().style.getPropertyValue("--color-accent")).toBe("")
  })
})
