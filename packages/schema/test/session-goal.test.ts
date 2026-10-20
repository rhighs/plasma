import { expect, test } from "bun:test"
import { SessionGoal } from "../src/session-goal.js"

test("command reads status, clear and a new condition from the /goal argument", () => {
  expect(SessionGoal.command("")).toEqual({ type: "status" })
  expect(SessionGoal.command(" Status ")).toEqual({ type: "status" })
  expect(SessionGoal.command("CLEAR")).toEqual({ type: "clear" })
  expect(SessionGoal.command("  Ship the parser ")).toEqual({ type: "set", text: "Ship the parser" })
  expect(SessionGoal.command("clear the backlog")).toEqual({ type: "set", text: "clear the backlog" })
})

test("start asks the agent to begin and marks the synthetic message", () => {
  expect(SessionGoal.start("Ship the parser")).toEqual({
    text: "The user set the session goal. Start working toward it.",
    description: "Goal set: Ship the parser",
    metadata: { goal: "start" },
  })
  expect(SessionGoal.markOf(SessionGoal.start("x").metadata)).toBe("start")
})

test("goal metadata keeps the session's other metadata", () => {
  const metadata = SessionGoal.withGoal({ theme: "dark" }, { text: "Ship the parser", status: "active" })
  expect(metadata).toEqual({ theme: "dark", goal: { text: "Ship the parser", status: "active" } })
  expect(SessionGoal.withGoal<unknown>(metadata, undefined)).toEqual({ theme: "dark" })
})

test("goal metadata keeps recorded acceptance criteria and evidence", () => {
  const evidence = { "tests pass": { status: "met" as const, evidence: "bun test: 12 pass", time: 1 } }
  const goal = { text: "Ship the parser", status: "active" as const, acceptance: ["tests pass"], evidence }
  const metadata = SessionGoal.withGoal({}, goal)
  expect(metadata).toEqual({ goal })
  expect(SessionGoal.fromMetadata(metadata)).toEqual(goal)
})

test("summary reports the state and how many criteria have met evidence", () => {
  expect(SessionGoal.summary(undefined)).toBe("No goal set")
  expect(SessionGoal.summary({ text: "Ship", status: "paused" })).toBe("Goal paused: Ship")
  expect(
    SessionGoal.summary({
      text: "Ship",
      status: "active",
      acceptance: ["a", "b"],
      evidence: { a: { status: "met", evidence: "ok", time: 1 }, b: { status: "unmet", evidence: "no", time: 2 } },
    }),
  ).toBe("Goal active: Ship (1/2 criteria met)")
})
