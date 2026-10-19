import { describe, expect, it } from "vitest"
import { goalStartPrompt, parseGoalCommand } from "./goal"

describe("goal command", () => {
  it("parses set, status and clear", () => {
    expect(parseGoalCommand("/goal Ship the parser")).toEqual({ type: "set", text: "Ship the parser" })
    expect(parseGoalCommand("/goal")).toEqual({ type: "status" })
    expect(parseGoalCommand("  /GOAL status ")).toEqual({ type: "status" })
    expect(parseGoalCommand("/goal clear")).toEqual({ type: "clear" })
  })

  it("keeps multi-line conditions", () => {
    expect(parseGoalCommand("/goal a\nb")).toEqual({ type: "set", text: "a\nb" })
  })

  it("leaves ordinary prompts and similar commands alone", () => {
    expect(parseGoalCommand("fix /goal parsing")).toBeUndefined()
    expect(parseGoalCommand("/goals")).toBeUndefined()
    expect(parseGoalCommand("/goalpost x")).toBeUndefined()
  })

  it("asks the agent to begin work", () => {
    expect(goalStartPrompt("Ship it")).toBe("Work toward the session goal: Ship it")
  })
})
