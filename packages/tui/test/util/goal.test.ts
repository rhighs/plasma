import { expect, test } from "bun:test"
import { goalMetadata, goalRun, goalSet } from "../../src/util/goal"

test("goalSet starts an active goal and asks the agent to begin", () => {
  expect(goalSet("Ship the parser")).toEqual({
    goal: { text: "Ship the parser", status: "active" },
    start: expect.objectContaining({ description: "Goal set: Ship the parser" }),
  })
  expect(goalSet("Ship the lexer").goal).toEqual({ text: "Ship the lexer", status: "active" })
})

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

test("goal metadata keeps the session's other metadata", () => {
  const metadata = goalMetadata({ theme: "dark" }, { text: "Ship the parser", status: "active" })
  expect(metadata).toEqual({ theme: "dark", goal: { text: "Ship the parser", status: "active" } })
  expect(goalMetadata(metadata, undefined)).toEqual({ theme: "dark" })
})

test("goal metadata keeps recorded acceptance criteria and evidence", () => {
  const evidence = { "tests pass": { status: "met" as const, evidence: "bun test: 12 pass", time: 1 } }
  expect(goalMetadata({}, { text: "Ship the parser", status: "active", acceptance: ["tests pass"], evidence })).toEqual(
    {
      goal: { text: "Ship the parser", status: "active", acceptance: ["tests pass"], evidence },
    },
  )
})
