import { describe, expect, test } from "vitest"
import { syncGuiConfig } from "./guiConfig"

function store(init: Record<string, string> = {}) {
  const map = new Map(Object.entries(init))
  return {
    map,
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
  }
}

describe("syncGuiConfig", () => {
  test("yaml values win over storage", () => {
    const s = store({ "supercode.uiScale": "1", "supercode.maskEmails": "0" })
    const res = syncGuiConfig("appearance:\n  ui_scale: 1.4\ndisplay:\n  mask_emails: true\n", s)
    expect(res.changed).toBe(true)
    expect(s.map.get("supercode.uiScale")).toBe("1.4")
    expect(s.map.get("supercode.maskEmails")).toBe("1")
  })

  test("storage seeds keys the yaml lacks and keeps comments", () => {
    const s = store({ "supercode.colorScheme": "dark" })
    const res = syncGuiConfig("# mine\nappearance:\n  ui_scale: 1\n", s)
    expect(res.changed).toBe(true)
    expect(res.text).toContain("# mine")
    expect(res.text).toContain("color_scheme: dark")
  })

  test("missing file is seeded entirely from storage", () => {
    const res = syncGuiConfig(null, store({ "supercode.maskEmails": "1" }))
    expect(res.text).toContain("mask_emails: true")
  })

  test("invalid yaml changes nothing", () => {
    const s = store({ "supercode.uiScale": "1" })
    expect(syncGuiConfig("a: [", s)).toEqual({ changed: false, text: null })
    expect(s.map.get("supercode.uiScale")).toBe("1")
  })

  test("wrong types are ignored", () => {
    const s = store({ "supercode.uiScale": "1" })
    expect(syncGuiConfig("appearance:\n  ui_scale: big\n", s).changed).toBe(false)
  })
})
