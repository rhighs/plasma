import { describe, expect, it } from "vitest"
import { applyGoal, parseGoalCommand, readGoal, withGoal } from "./goalCommand"

describe("goal command", () => {
  it("parses view, control words and goal text", () => {
    expect(parseGoalCommand("/goal")).toEqual({ kind: "view" })
    expect(parseGoalCommand("  /goal  PAUSE ")).toEqual({ kind: "pause" })
    expect(parseGoalCommand("/goal clear the cache layer")).toEqual({ kind: "set", text: "clear the cache layer" })
    expect(parseGoalCommand("/goal status")).toEqual({ kind: "view" })
    expect(parseGoalCommand("/goals")).toBeUndefined()
    expect(parseGoalCommand("hello /goal")).toBeUndefined()
  })

  it("ignores malformed metadata", () => {
    expect(readGoal({ goal: "continue" })).toBeUndefined()
    expect(readGoal({ goal: { text: "x", status: "done" } })).toBeUndefined()
    expect(readGoal({ goal: { text: "x", status: "paused" } })).toEqual({ text: "x", status: "paused" })
  })

  it("replaces a set goal and keeps evidence on resume", () => {
    const cur = {
      text: "a",
      status: "paused" as const,
      evidence: { c: { status: "met" as const, evidence: "t", time: 1 } },
    }
    expect(applyGoal(cur, { kind: "resume" }).goal).toEqual({ ...cur, status: "active" })
    expect(applyGoal(cur, { kind: "set", text: "b" }).goal).toEqual({ text: "b", status: "active" })
    expect(withGoal({ goal: cur, k: 1 }, undefined)).toEqual({ k: 1 })
  })
})
