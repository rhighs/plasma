import { describe, expect, it } from "vitest"
import { setHarnessAvailability } from "./availabilityState"
import { pickTextHarness } from "./textHarness"

describe("text harness selection", () => {
  it("prefers the server over native CLIs", () => {
    setHarnessAvailability({ supercode: true, claude: true, codex: true })
    expect(pickTextHarness()).toBe("supercode")
  })

  it("prefers the server over an available preferred native harness", () => {
    setHarnessAvailability({ supercode: true, claude: true, codex: true })
    expect(pickTextHarness("codex")).toBe("supercode")
  })

  it("falls back to the preferred native harness when the server is unavailable", () => {
    setHarnessAvailability({ supercode: false, claude: true, codex: true })
    expect(pickTextHarness("codex")).toBe("codex")
  })

  it("falls back to a native CLI when the server is unavailable", () => {
    setHarnessAvailability({ supercode: false, claude: true, codex: false })
    expect(pickTextHarness()).toBe("claude")
  })

  it("defaults to the server when nothing is available", () => {
    setHarnessAvailability({ supercode: false, claude: false, codex: false })
    expect(pickTextHarness()).toBe("supercode")
  })
})
