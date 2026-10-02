import { describe, expect, test } from "bun:test"
import { resolveSparklineRamp, sparkline } from "../../src/component/progress/sparkline"

describe("sparkline", () => {
  test("renders two braille values per cell at four levels each", () => {
    expect(sparkline([0, 1], { width: 1, ramp: "braille" })).toBe("⣸")
    expect(sparkline([1, 1, 1], { width: 2, ramp: "braille" })).toBe("⣀⣀")
  })

  test("renders block and ascii ramps one value per cell", () => {
    expect(sparkline([0, 10], { width: 2, ramp: "block" })).toBe("▁█")
    expect(sparkline([0, 10], { width: 2, ramp: "ascii" })).toBe("_@")
  })

  test("clips to whole cells from the left and pads missing cells", () => {
    expect(sparkline([1, 2, 3], { width: 1, ramp: "braille" })).toBe("⣾")
    expect(sparkline([5], { width: 3, ramp: "block" })).toBe("▁▁▁")
    expect(sparkline([1, 2, 3, 4], { width: 2, ramp: "block" })).toBe("▆█")
  })

  test("keeps glyphs inside the cached ramp for out-of-range values", () => {
    expect(sparkline([-1_000, 0, 1_000_000], { width: 3, ramp: "block" })).toBe("▁▁█")
    const braille = sparkline([-1_000, 0, 1_000_000], { width: 2, ramp: "braille" })
    for (const glyph of braille) {
      const code = glyph.codePointAt(0)!
      expect(code).toBeGreaterThanOrEqual(0x2800)
      expect(code).toBeLessThanOrEqual(0x28ff)
    }
    expect(sparkline([], { width: 4, ramp: "braille" })).toBe("    ")
    expect(sparkline([1], { width: 0, ramp: "braille" })).toBe("")
  })

  test("returns the same cached glyph strings on repeat calls", () => {
    const first = sparkline([3, 1, 4, 1, 5, 9, 2, 6], { width: 4, ramp: "braille" })
    expect(sparkline([3, 1, 4, 1, 5, 9, 2, 6], { width: 4, ramp: "braille" })).toBe(first)
    expect(first).toBe("⣄⣄⣾⣰")
  })
})

describe("resolveSparklineRamp", () => {
  test("picks braille for unicode-measuring renderers and ascii for wcwidth", () => {
    expect(resolveSparklineRamp("unicode")).toBe("braille")
    expect(resolveSparklineRamp("unicode-wide")).toBe("braille")
    expect(resolveSparklineRamp("wcwidth")).toBe("ascii")
    expect(resolveSparklineRamp(undefined)).toBe("ascii")
  })

  test("lets the configured override win, including block for terminals without braille", () => {
    expect(resolveSparklineRamp("unicode", "block")).toBe("block")
    expect(resolveSparklineRamp("unicode", "ascii")).toBe("ascii")
    expect(resolveSparklineRamp("wcwidth", "braille")).toBe("braille")
  })
})
