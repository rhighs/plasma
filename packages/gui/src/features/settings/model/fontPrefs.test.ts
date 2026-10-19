// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import {
  applyFontPrefs,
  FONT_CHANGE_EVENT,
  FONT_PREFS_DEFAULT,
  fontStack,
  isProportional,
  listSystemFonts,
  loadFontPrefs,
  saveFontPrefs,
} from "./fontPrefs"

beforeEach(() => {
  localStorage.clear()
  document.documentElement.removeAttribute("style")
  document.documentElement.className = ""
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe("font stacks", () => {
  it("quotes names, keeps generics and appends a per-target fallback", () => {
    expect(fontStack("editor", "Fira Code, 'JetBrains Mono', monospace")).toBe(
      '"Fira Code", "JetBrains Mono", monospace, ui-monospace, monospace',
    )
    expect(fontStack("ui", "Inter")).toBe('"Inter", system-ui, sans-serif')
    expect(fontStack("terminal", "Hack")).toContain('"Symbols Nerd Font"')
  })

  it("drops names that could escape the declaration and yields no stack when none remain", () => {
    expect(fontStack("ui", 'Evil"; background: url(x); }')).toBeNull()
    expect(fontStack("ui", "a{b}, Good")).toBe('"Good", system-ui, sans-serif')
    expect(fontStack("ui", "  ")).toBeNull()
  })
})

describe("persistence", () => {
  it("round-trips valid prefs and clamps size and weight", () => {
    saveFontPrefs({
      ...FONT_PREFS_DEFAULT,
      editor: { family: "Fira Code", weight: 600, size: 99 },
      terminal: { family: "Hack", weight: 450, size: 2 },
    })
    const loaded = loadFontPrefs()
    expect(loaded.editor).toEqual({ family: "Fira Code", weight: 600, size: 32 })
    expect(loaded.terminal).toEqual({ family: "Hack", weight: 400, size: 8 })
    expect(loaded.ui).toEqual(FONT_PREFS_DEFAULT.ui)
  })

  it("falls back to defaults for corrupt or hostile storage", () => {
    localStorage.setItem("supercode.fonts", "{nope")
    expect(loadFontPrefs()).toEqual(FONT_PREFS_DEFAULT)
    localStorage.setItem("supercode.fonts", JSON.stringify({ ui: { family: 5, weight: "x", size: "big" }, editor: 7 }))
    expect(loadFontPrefs()).toEqual(FONT_PREFS_DEFAULT)
  })

  it("stores nothing once everything is reset to defaults", () => {
    saveFontPrefs({ ...FONT_PREFS_DEFAULT, ui: { family: "Inter", weight: 400, size: 13 } })
    expect(localStorage.getItem("supercode.fonts")).not.toBeNull()
    saveFontPrefs(FONT_PREFS_DEFAULT)
    expect(localStorage.getItem("supercode.fonts")).toBeNull()
  })
})

describe("applying", () => {
  it("sets the CSS variables, toggles the interface font class and notifies listeners", () => {
    const seen = vi.fn()
    window.addEventListener(FONT_CHANGE_EVENT, seen)
    applyFontPrefs({
      ui: { family: "Inter", weight: 500, size: 13 },
      editor: { family: "Fira Code", weight: 300, size: 15 },
      terminal: { family: "Hack", weight: 700, size: 12 },
    })
    const style = document.documentElement.style
    expect(style.getPropertyValue("--font-sans")).toBe('"Inter", system-ui, sans-serif')
    expect(style.getPropertyValue("--font-mono")).toContain('"Fira Code"')
    expect(style.getPropertyValue("--font-terminal")).toContain('"Hack"')
    expect(style.getPropertyValue("--editor-font-size")).toBe("15px")
    expect(style.getPropertyValue("--terminal-font-size")).toBe("12")
    expect(style.getPropertyValue("--ui-font-weight")).toBe("500")
    expect(document.documentElement.classList.contains("has-ui-font")).toBe(true)
    expect(seen).toHaveBeenCalledOnce()

    applyFontPrefs(FONT_PREFS_DEFAULT)
    expect(style.getPropertyValue("--font-sans")).toBe("")
    expect(style.getPropertyValue("--font-terminal")).toBe("")
    expect(document.documentElement.classList.contains("has-ui-font")).toBe(false)
    window.removeEventListener(FONT_CHANGE_EVENT, seen)
  })
})

describe("detection and enumeration", () => {
  it("flags a family whose glyph widths differ as proportional", () => {
    const widths: Record<string, [number, number]> = { '"Inter"': [30, 90], '"Hack"': [60, 60] }
    const measure = (family: string, text: string) => widths[family][text.startsWith("i") ? 0 : 1]
    expect(isProportional("Inter", measure)).toBe(true)
    expect(isProportional("Hack", measure)).toBe(false)
    expect(isProportional("", measure)).toBe(false)
  })

  it("lists installed families sorted and deduplicated, or null when unavailable or denied", async () => {
    const query = async () => [{ family: "Zed" }, { family: "Alpha" }, { family: "Zed" }]
    expect(await listSystemFonts(query)).toEqual(["Alpha", "Zed"])
    expect(await listSystemFonts(null)).toBeNull()
    expect(
      await listSystemFonts(async () => {
        throw new Error("denied")
      }),
    ).toBeNull()
  })
})
