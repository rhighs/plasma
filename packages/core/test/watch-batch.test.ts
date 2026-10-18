import { describe, expect, test } from "bun:test"
import { WatchBatch } from "@supercode/core/watch/batch"

const window = (lines: readonly string[], start = 0) =>
  lines.reduce((state, line) => WatchBatch.push(state, line), WatchBatch.empty(start))

describe("watch batch", () => {
  test("normalises ANSI, timestamps, hex ids and numbers into one signature", () => {
    expect(
      WatchBatch.normalize(
        "\x1b[31m2026-10-15T10:00:01.123Z ERROR connect ECONNREFUSED 127.0.0.1:5432 id=abc12345\x1b[0m",
      ),
    ).toBe("<ts> ERROR connect ECONNREFUSED <n>.<n>.<n>.<n>:<n> id=<hex>")
    expect(WatchBatch.signature("10:00:01 retry 3/10")).toBe(WatchBatch.signature("10:00:02 retry 7/10"))
    expect(WatchBatch.signature("retry 3/10")).toBe("retry <n>/<n>")
  })

  test("keeps words spelled from only a-f readable", () => {
    expect(WatchBatch.signature("decade faded bead")).toBe("decade faded bead")
  })

  test("collapses repeats into one signature with a count", () => {
    const state = window(["ECONNREFUSED", "ECONNREFUSED", "retry 1/10", "retry 2/10", "ECONNREFUSED"])
    expect(state.lines).toBe(5)
    expect(state.first).toBe("ECONNREFUSED")
    expect(state.counts).toEqual([
      { signature: "ECONNREFUSED", count: 3 },
      { signature: "retry <n>/<n>", count: 2 },
    ])
  })

  test("opens one window and flushes one item per window duration", () => {
    const state = window(["ECONNREFUSED"], 1_000)
    expect(WatchBatch.due(state, 1_500, 1_000)).toBe(false)
    expect(WatchBatch.due(state, 2_000, 1_000)).toBe(true)

    const flushed = WatchBatch.flush(state, { now: 2_000, windowMs: 1_000, used: 0 })
    expect(flushed.item).toBe("1 matching line in 1s · first: ECONNREFUSED\nECONNREFUSED")
    expect(flushed.lines).toBe(1)
    expect(flushed.state.lines).toBe(0)
    expect(flushed.state.windowStartedAt).toBe(2_000)
  })

  test("renders a chatty window as one bounded item with per-signature counts", () => {
    const lines = [
      ...Array.from({ length: 11 }, () => "ECONNREFUSED"),
      ...Array.from({ length: 2 }, (_, i) => `retry ${i + 1}/10`),
    ]
    const flushed = WatchBatch.flush(window(lines), { now: 10_000, windowMs: 10_000, used: 0 })
    expect(flushed.item).toBe("13 matching lines in 10s · first: ECONNREFUSED\nECONNREFUSED ×11 · retry <n>/<n> ×2")
    expect(flushed.lines).toBe(13)
  })

  test("truncates the surfaced raw line to the line limit", () => {
    const long = `head ${"x".repeat(900)}`
    const flushed = WatchBatch.flush(window([long]), { now: 1_000, windowMs: 1_000, used: 0 })
    expect(flushed.item).toContain(`first: ${WatchBatch.limit(long)}`)
    expect(flushed.item!.length).toBeLessThan(700)
  })

  test("bounds the signature list and counts the remainder", () => {
    const flushed = WatchBatch.flush(
      window(Array.from({ length: 15 }, (_, i) => `signature-${String.fromCharCode(97 + i)}`)),
      { now: 1_000, windowMs: 1_000, used: 0 },
    )
    expect(flushed.item).toContain("+5 more signatures")
  })

  test("suppresses a window over the minute budget and reports it on the next item", () => {
    const over = WatchBatch.flush(window(["ECONNREFUSED", "ECONNREFUSED"]), {
      now: 10_000,
      windowMs: 10_000,
      used: WatchBatch.LINES_PER_MINUTE,
    })
    expect(over.item).toBeUndefined()
    expect(over.suppressed).toBe(2)
    expect(over.state.suppressed).toBe(2)

    const next = WatchBatch.flush(WatchBatch.push(over.state, "ECONNREFUSED"), {
      now: 20_000,
      windowMs: 10_000,
      used: 0,
    })
    expect(next.item).toContain("2 matching lines suppressed by the 200/minute budget")
    expect(next.state.suppressed).toBe(0)
  })

  test("flushes an idle window without an item", () => {
    const state = WatchBatch.empty(5_000)
    const flushed = WatchBatch.flush(state, { now: 6_000, windowMs: 1_000, used: 0 })
    expect(flushed.item).toBeUndefined()
    expect(flushed.lines).toBe(0)
    expect(flushed.state.windowStartedAt).toBe(6_000)
  })
})
