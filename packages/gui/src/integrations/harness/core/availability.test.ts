import { describe, expect, it } from "vitest"
import { probeHarnessAvailability } from "./availability"
import { isHarnessAvailable } from "./availabilityState"
import { registerHarness } from "./registry"
import type { HarnessAdapter } from "./registry"
import { pickTextHarness } from "./textHarness"

describe("supercode availability probe", () => {
  it("marks the server unavailable without a connection so text falls back", async () => {
    registerHarness({ id: "supercode", live: true } as HarnessAdapter)
    registerHarness({ id: "codex", live: true } as HarnessAdapter)
    await probeHarnessAvailability({ force: true })
    expect(isHarnessAvailable("supercode")).toBe(false)
    expect(pickTextHarness("codex")).toBe("codex")
  })
})
