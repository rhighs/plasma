import { describe, expect, it } from "vitest"
import { pickTextHarness } from "./textHarness"

describe("text harness selection", () => {
  it("uses the generic server client", () => {
    expect(pickTextHarness()).toBe("supercode")
  })

  it("does not turn an external harness preference into a desktop process", () => {
    expect(pickTextHarness("codex")).toBe("supercode")
    expect(pickTextHarness("claude")).toBe("supercode")
  })
})
