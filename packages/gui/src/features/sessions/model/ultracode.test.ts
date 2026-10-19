import { describe, expect, it } from "vitest"
import {
  outgoingText,
  splitBySpans,
  stripUltracode,
  ultracodeBadge,
  ultracodeHighlight,
  ultracodeSpans,
} from "./ultracode"

describe("ultracode highlight", () => {
  it("marks keyword spans only while the session is off and the keyword is not ignored", () => {
    const text = "please ultracode this"
    expect(ultracodeHighlight({ text, sessionOn: false, ignored: false })).toEqual([{ start: 7, end: 16 }])
    expect(ultracodeHighlight({ text, sessionOn: true, ignored: false })).toEqual([])
    expect(ultracodeHighlight({ text, sessionOn: false, ignored: true })).toEqual([])
    expect(ultracodeHighlight({ text: "/ultracode x", sessionOn: false, ignored: false })).toEqual([])
  })

  it("splits text around spans without losing characters", () => {
    const text = "a ultracode b ULTRACODE"
    const segs = splitBySpans(text, ultracodeSpans(text))
    expect(segs.map((s) => s.text).join("")).toBe(text)
    expect(segs.filter((s) => s.hit).map((s) => s.text)).toEqual(["ultracode", "ULTRACODE"])
    expect(splitBySpans("plain", [])).toEqual([{ text: "plain", hit: false }])
  })
})

describe("ultracode keyword", () => {
  it("finds the keyword as a whole word, case-insensitively", () => {
    expect(ultracodeSpans("ultracode build this")).toEqual([{ start: 0, end: 9 }])
    expect(ultracodeSpans("UltraCode build this")).toEqual([{ start: 0, end: 9 }])
    expect(ultracodeSpans("two ultracode and ULTRACODE")).toEqual([
      { start: 4, end: 13 },
      { start: 18, end: 27 },
    ])
  })

  it("ignores words that merely contain the keyword", () => {
    expect(ultracodeSpans("ultracodes build this")).toEqual([])
    expect(ultracodeSpans("an ultracodex")).toEqual([])
  })

  it("skips slash commands and quoted, bracketed or tagged text", () => {
    expect(ultracodeSpans("/ultracode build this")).toEqual([])
    expect(ultracodeSpans('say "ultracode" out loud')).toEqual([])
    expect(ultracodeSpans("wrap it in [ultracode] brackets")).toEqual([])
    expect(ultracodeSpans("a <ultracode> tag")).toEqual([])
    expect(ultracodeSpans("an 'ultracode' quote")).toEqual([])
    expect(ultracodeSpans("don't run ultracode")).toEqual([{ start: 10, end: 19 }])
  })

  it("skips path-like neighbours", () => {
    expect(ultracodeSpans("docs/ultracode.md")).toEqual([])
    expect(ultracodeSpans("ultracode.ts is a file")).toEqual([])
    expect(ultracodeSpans("-ultracode")).toEqual([])
    expect(ultracodeSpans("ultracode?")).toEqual([])
    expect(ultracodeSpans("run ultracode. Now")).toEqual([{ start: 4, end: 13 }])
  })

  it("strips only real keyword occurrences and tidies the gap", () => {
    expect(stripUltracode("ultracode build this")).toBe("build this")
    expect(stripUltracode("please ultracode build this")).toBe("please build this")
    expect(stripUltracode("build this ultracode")).toBe("build this")
    expect(stripUltracode("ultracode")).toBe("")
    expect(stripUltracode('say "ultracode"')).toBe('say "ultracode"')
    expect(stripUltracode("see docs/ultracode.md")).toBe("see docs/ultracode.md")
  })
})

describe("ultracode feedback", () => {
  it("offers ignore, then undo, only while the session mode is off", () => {
    const text = "ultracode fix it"
    expect(ultracodeBadge({ text, sessionOn: false, ignored: false })).toMatchObject({
      hint: "ignore",
      tone: "activity",
    })
    expect(ultracodeBadge({ text, sessionOn: false, ignored: true })).toMatchObject({ hint: "undo", tone: "muted" })
    expect(ultracodeBadge({ text, sessionOn: true, ignored: false })).toBeUndefined()
    expect(ultracodeBadge({ text: "/ultracode", sessionOn: false, ignored: false })).toBeUndefined()
  })

  it("removes the keyword from the sent text only when ignored", () => {
    expect(outgoingText("ultracode fix it", true)).toBe("fix it")
    expect(outgoingText("ultracode fix it", false)).toBe("ultracode fix it")
  })
})
