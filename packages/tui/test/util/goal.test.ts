import { expect, test } from "bun:test"
import { goalRun } from "../../src/util/goal"

test("goal run reads the running time and evaluated turns back from the transcript", () => {
  const message = (type: string, text: string, created: number, metadata?: Record<string, unknown>) =>
    ({ type, id: text, time: { created }, text, ...(metadata ? { metadata } : {}) }) as never
  expect(goalRun([])).toEqual({ turns: 0 })
  expect(
    goalRun([
      message("user", "start", 100),
      message("assistant", "working", 110),
      message("synthetic", "continue", 120, { goal: "continue" }),
      message("assistant", "more", 130),
      message("synthetic", "continue", 140, { goal: "continue" }),
    ]),
  ).toEqual({ startedAt: 100, turns: 2 })
  // A goal start counts as the beginning even after older prompts.
  expect(goalRun([message("user", "older", 10), message("synthetic", "goal", 50, { goal: "start" })])).toEqual({
    startedAt: 50,
    turns: 0,
  })
})
