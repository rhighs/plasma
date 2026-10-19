import { describe, expect, it } from "vitest"
import { SETTINGS_INDEX } from "../../settings/model/settings"
import { rankPalette } from "./palette"

const cmds = [{ id: "reload", label: "Reload Supercode", hint: "R" }]

describe("rankPalette", () => {
  it("lists only commands for an empty query", () => {
    expect(rankPalette("", cmds).map((i) => i.kind)).toEqual(["command"])
  })

  it("returns settings with their section scope and anchor", () => {
    const entry = SETTINGS_INDEX[0]
    const hit = rankPalette(entry.label, cmds).find((i) => i.settingId === entry.id)!
    expect(hit.kind).toBe("setting")
    expect(hit.section).toBe(entry.section)
    expect(hit.scope).toBeTruthy()
    expect(hit.positions.length).toBeGreaterThan(0)
  })

  it("matches settings by keywords without highlight", () => {
    const entry = SETTINGS_INDEX.find((e) => e.keywords)!
    const word = entry.keywords!.split(" ")[0]
    expect(rankPalette(word, cmds).some((i) => i.settingId === entry.id)).toBe(true)
  })

  it("ranks deterministically with label matches first", () => {
    const a = rankPalette("mcp", cmds)
    expect(a.map((i) => i.key)).toEqual(rankPalette("mcp", cmds).map((i) => i.key))
    expect(a[0].label.toLowerCase()).toContain("mcp")
  })

  it("keeps commands and returns nothing for no match", () => {
    expect(rankPalette("rsc", cmds).some((i) => i.command === "reload")).toBe(true)
    expect(rankPalette("zzzzqqq", cmds)).toEqual([])
  })

  it("bounds the result count", () => {
    expect(rankPalette("e", cmds, 5).length).toBeLessThanOrEqual(5)
  })
})
