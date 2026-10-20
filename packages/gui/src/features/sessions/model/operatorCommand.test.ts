import { describe, expect, it } from "vitest"
import { isOperatorUserTurn, operatorUserPrompt } from "./operatorCommand"

describe("legacy app transcript turns", () => {
  it("recognizes persisted app markers without enabling a command", () => {
    expect(isOperatorUserTurn({ id: "saved", role: "user", text: "list notes", supercode: true })).toBe(true)
    expect(isOperatorUserTurn({ id: "draft", role: "user", text: "list notes", supercode: true, draft: true })).toBe(
      false,
    )
  })

  it("renders legacy prefixes as ordinary saved prompts", () => {
    for (const prefix of ["/operator", "/assistant", "/supercode"]) {
      const turn = { id: prefix, role: "user" as const, text: `${prefix} list notes` }
      expect(isOperatorUserTurn(turn)).toBe(true)
      expect(operatorUserPrompt(turn)).toBe("list notes")
    }
    expect(operatorUserPrompt({ id: "empty", role: "user", text: "/operator" })).toBe("Continue this conversation.")
  })
})
