import { expect, test } from "bun:test"
import { GOAL_USAGE, goalChange, goalMetadata } from "../../src/util/goal"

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
  expect(goalChange("pause", undefined)).toMatchObject({ type: "error" })
  expect(goalChange("Ship the parser", active)).toEqual({ type: "error", message: GOAL_USAGE })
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
