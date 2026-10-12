import { describe, expect, test } from "bun:test"
import { coast, intensityAt, smootherstep } from "../../src/component/tab-pulse"

describe("smootherstep", () => {
  test("clamps outside 0..1 and eases at both ends", () => {
    expect(smootherstep(0)).toBe(0)
    expect(smootherstep(1)).toBe(1)
    expect(smootherstep(0.5)).toBe(0.5)
    // Flat at the ends: a small step barely moves the value there, and moves it fastest mid-ramp.
    expect(smootherstep(0.01)).toBeLessThan(0.01)
    expect(smootherstep(0.99)).toBeGreaterThan(0.99)
  })
})

describe("intensityAt", () => {
  test("is brightest at the front and falls off behind it", () => {
    expect(intensityAt(10, 10, 4, 18)).toBe(1)
    expect(intensityAt(9, 10, 4, 18)).toBeLessThan(1)
    expect(intensityAt(0, 10, 4, 18)).toBeLessThan(intensityAt(9, 10, 4, 18))
  })

  test("fades ahead of the front over the head distance", () => {
    expect(intensityAt(11, 10, 4, 18)).toBeLessThan(1)
    expect(intensityAt(14, 10, 4, 18)).toBe(0)
    expect(intensityAt(20, 10, 4, 18)).toBe(0)
  })
})

describe("coast", () => {
  test("ramps in, runs linear, and ramps out", () => {
    expect(coast(0)).toBe(0)
    expect(coast(1)).toBe(1)
    expect(coast(0.5)).toBeCloseTo(0.5, 5)
    expect(coast(0.1)).toBeLessThan(0.1)
    expect(coast(0.9)).toBeGreaterThan(0.9)
  })
})
