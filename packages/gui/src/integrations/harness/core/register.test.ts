import { describe, expect, it } from "vitest"
import { getHarness, isLiveHarness } from "./registry"
import { registerBuiltinHarnesses } from "./register"

describe("builtin harness registration", () => {
  it("registers only the server harness without a native runtime", () => {
    registerBuiltinHarnesses()
    expect(isLiveHarness("supercode")).toBe(true)
    expect(getHarness("claude")).toBeUndefined()
    expect(getHarness("codex")).toBeUndefined()
  })

  it("adds the native adapters when the native runtime is present", () => {
    registerBuiltinHarnesses({ native: true })
    expect(isLiveHarness("supercode")).toBe(true)
    expect(isLiveHarness("claude")).toBe(true)
    expect(isLiveHarness("codex")).toBe(true)
  })
})
