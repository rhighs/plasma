import { describe, expect, it } from "vitest"
import type { Session } from "./session"
import { confirmedSupercodeSwitch, pendingSupercodeSwitch, rejectedSupercodeSwitch } from "./supercodeSwitch"

const current: Session = {
  id: "thread",
  harness: "supercode",
  providerSessionId: "sc_existing",
  cwd: "/repo",
  model: "supercode:custom/old",
  modelSettings: { variant: "plain" },
  runtimeMode: "supervised",
  title: "Session",
  blocks: [],
}

describe("server-owned model switch state", () => {
  it("keeps effective selection while pending and commits only on confirmation", () => {
    const pending = pendingSupercodeSwitch(current, "supercode:custom/new", { variant: "deep" })
    expect(pending.model).toBe("supercode:custom/old")
    expect(pending.modelSettings).toEqual({ variant: "plain" })
    expect(pending.pendingModelSwitch).toMatchObject({
      model: "supercode:custom/new",
      status: "pending",
      settings: { variant: "deep" },
    })
    const confirmed = confirmedSupercodeSwitch(pending, "supercode:custom/new", { variant: "deep" })
    expect(confirmed.model).toBe("supercode:custom/new")
    expect(confirmed.modelSettings).toEqual({ variant: "deep" })
    expect(confirmed.pendingModelSwitch).toBeUndefined()
    expect(confirmed.providerSessionId).toBe("sc_existing")
  })

  it("restores the effective model and retains a retryable candidate after rejection", () => {
    const pending = pendingSupercodeSwitch(current, "supercode:custom/new", { variant: "deep" })
    const failed = rejectedSupercodeSwitch(
      pending,
      "supercode:custom/new",
      { variant: "deep" },
      new Error("Unknown variant"),
    )
    expect(failed.model).toBe("supercode:custom/old")
    expect(failed.modelSettings.variant).toBe("plain")
    expect(failed.pendingModelSwitch).toEqual({
      model: "supercode:custom/new",
      settings: { variant: "deep" },
      status: "error",
      error: "Unknown variant",
    })
  })
})
