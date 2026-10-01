import { expect, test } from "bun:test"
import { stripUltracode, ultracodeGlow, ultracodeSpans } from "../../src/prompt/ultracode"

test("finds the keyword as a whole word, case-insensitively", () => {
  expect(ultracodeSpans("ultracode build this")).toEqual([{ start: 0, end: 9 }])
  expect(ultracodeSpans("UltraCode build this")).toEqual([{ start: 0, end: 9 }])
  expect(ultracodeSpans("please run ultracode on it")).toEqual([{ start: 11, end: 20 }])
  expect(ultracodeSpans("two ultracode and ULTRACODE")).toEqual([
    { start: 4, end: 13 },
    { start: 18, end: 27 },
  ])
})

test("ignores words that merely contain the keyword", () => {
  expect(ultracodeSpans("ultracodes build this")).toEqual([])
  expect(ultracodeSpans("an ultracodex")).toEqual([])
})

test("skips slash commands and quoted, bracketed or tagged text", () => {
  expect(ultracodeSpans("/ultracode build this")).toEqual([])
  expect(ultracodeSpans('say "ultracode" out loud')).toEqual([])
  expect(ultracodeSpans("wrap it in [ultracode] brackets")).toEqual([])
  expect(ultracodeSpans("a <ultracode> tag")).toEqual([])
  expect(ultracodeSpans("an 'ultracode' quote")).toEqual([])
  expect(ultracodeSpans("don't run ultracode")).toEqual([{ start: 10, end: 19 }])
})

test("skips path-like neighbours", () => {
  expect(ultracodeSpans("docs/ultracode.md")).toEqual([])
  expect(ultracodeSpans("ultracode.ts is a file")).toEqual([])
  expect(ultracodeSpans("-ultracode")).toEqual([])
  expect(ultracodeSpans("ultracode?")).toEqual([])
  expect(ultracodeSpans("run ultracode. Now")).toEqual([{ start: 4, end: 13 }])
})

test("glow marks every character and sweeps a shimmer across the word", () => {
  const spans = [{ start: 10, end: 19 }]
  const marks = ultracodeGlow(spans, 0)
  expect(marks).toHaveLength(9)
  expect(marks.map((mark) => mark.color)).toEqual([0, 1, 2, 3, 4, 5, 6, 0, 1])
  // The sweep starts ten characters before the span: it is still off the word
  // at tick 0, and by tick 11 the highlight has swept across the first three
  // characters.
  expect(marks.filter((mark) => mark.shimmer)).toEqual([])
  expect(
    ultracodeGlow(spans, 11)
      .filter((mark) => mark.shimmer)
      .map((mark) => mark.start),
  ).toEqual([10, 11, 12])
  expect(ultracodeGlow([], 3)).toEqual([])
})

test("strip removes the keyword and tidies the gap", () => {
  expect(stripUltracode("ultracode build this")).toBe("build this")
  expect(stripUltracode("please ultracode build this")).toBe("please build this")
  expect(stripUltracode("build this ultracode")).toBe("build this")
  expect(stripUltracode("ultracode")).toBe("")
  expect(stripUltracode('say "ultracode"')).toBe('say "ultracode"')
})
