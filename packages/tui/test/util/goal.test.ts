import { expect, test } from "bun:test"
import { GOAL_USAGE, goalChange, goalHeadline, goalMetadata, goalRun } from "../../src/util/goal"

const active = { text: "Ship the parser", status: "active" as const }

test("/goal set starts a goal and replaces the previous one", () => {
  expect(goalChange("set  Ship the parser ", undefined)).toEqual({
    type: "update",
    goal: active,
    start: expect.objectContaining({ description: "Goal set: Ship the parser" }),
    message: "Goal set",
  })
  expect(goalChange("set Another", { ...active, acceptance: ["tests pass"] })).toMatchObject({
    type: "update",
    goal: { text: "Another", status: "active" },
  })
  expect(goalChange("set", undefined)).toEqual({ type: "error", message: GOAL_USAGE })
})

test("/goal moves between active, paused, and completed only through the user", () => {
  expect(goalChange("pause", active)).toMatchObject({ goal: { status: "paused" } })
  expect(goalChange("pause", { ...active, status: "paused" })).toMatchObject({ type: "error" })
  expect(goalChange("resume", { ...active, status: "paused" })).toMatchObject({
    goal: { status: "active" },
    start: expect.objectContaining({ description: "Goal resumed" }),
  })
  expect(goalChange("resume", active)).toMatchObject({ type: "error" })
  expect(goalChange("done", active)).toMatchObject({ goal: { status: "completed" } })
  expect(goalChange("COMPLETE", { ...active, status: "paused" })).toMatchObject({ goal: { status: "completed" } })
  expect(goalChange("clear", active)).toMatchObject({ type: "update", goal: undefined })
  expect(goalChange("accept tests pass", active)).toMatchObject({ goal: { acceptance: ["tests pass"] } })
})

test("/goal without arguments shows the goal, and needs one for everything but set", () => {
  expect(goalChange(undefined, active)).toEqual({ type: "show" })
  expect(goalChange("  ", undefined)).toEqual({ type: "show" })
  expect(goalChange("status", active)).toEqual({ type: "show" })
  expect(goalChange("pause", undefined)).toMatchObject({ type: "error" })
  expect(goalChange("clear", undefined)).toMatchObject({ type: "error" })
})

test("/goal <condition> sets the goal without a subcommand, and replaces the current one", () => {
  expect(goalChange("Ship the parser", undefined)).toEqual({
    type: "update",
    goal: active,
    start: expect.objectContaining({ description: "Goal set: Ship the parser" }),
    message: "Goal set",
  })
  expect(goalChange("Ship the lexer", { ...active, acceptance: ["tests pass"] })).toMatchObject({
    type: "update",
    goal: { text: "Ship the lexer", status: "active" },
  })
})

test("/goal clear accepts the words people reach for", () => {
  for (const word of ["clear", "stop", "off", "reset", "none", "cancel"]) {
    expect(goalChange(word, active)).toMatchObject({ type: "update", goal: undefined })
    // A condition whose first word is a verb needs `set`, so the verb is not read as a command.
    expect(goalChange(`${word} ships the parser`, active)).toMatchObject({ type: "update", goal: undefined })
    expect(goalChange(`set ${word} ships the parser`, active)).toMatchObject({
      goal: { text: `${word} ships the parser` },
    })
  }
  expect(goalChange("Clear", { ...active, status: "completed" })).toMatchObject({ goal: undefined })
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

test("goal headline reports status, running time, turns and spend", () => {
  expect(goalHeadline(active, { startedAt: 1_000, turns: 3 }, { now: 1_000 + 12 * 60_000, cost: 0.42 })).toBe(
    "active · running 12m · 3 turns · $0.42",
  )
  expect(goalHeadline({ ...active, status: "completed" }, { turns: 1 }, { now: 0 })).toBe("completed · 1 turn")
  expect(goalHeadline(active, { turns: 0 }, { now: 0 })).toBe("active")
})

test("goal metadata keeps the session's other metadata", () => {
  const metadata = goalMetadata({ theme: "dark" }, { ...active, acceptance: ["tests pass"] })
  expect(metadata).toEqual({ theme: "dark", goal: { ...active, acceptance: ["tests pass"] } })
  expect(goalMetadata(metadata, undefined)).toEqual({ theme: "dark" })
})

test("goal changes keep recorded evidence", () => {
  const evidence = { "tests pass": { status: "met" as const, evidence: "bun test: 12 pass", time: 1 } }
  const withEvidence = { ...active, acceptance: ["tests pass"], evidence }
  const change = goalChange("pause", withEvidence)
  if (change.type !== "update") throw new Error("expected an update")
  expect(goalMetadata({}, change.goal)).toEqual({ goal: { ...withEvidence, status: "paused" } })
})
