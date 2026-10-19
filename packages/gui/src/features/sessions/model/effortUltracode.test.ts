import { describe, expect, it, vi } from "vitest"
import { ultracodeSettingsChange, ultracodeValues, withUltracodeEffort } from "./effortUltracode"
import { modelEffortSetting, type AgentModel } from "./models"

const model = (variants: string[]): AgentModel => ({
  id: "supercode:p/m",
  harness: "supercode",
  name: "m",
  provider: { id: "p", name: "P" },
  settings: variants.length
    ? [
        {
          id: "variant",
          label: "Variant",
          kind: "select",
          value: "",
          options: [{ value: "", label: "Default" }, ...variants.map((id) => ({ value: id, label: id }))],
        },
      ]
    : undefined,
})

describe("withUltracodeEffort", () => {
  it("appends ultracode after the configured variants", () => {
    const out = withUltracodeEffort(model(["low", "high"]), { on: false, set: vi.fn() })
    expect(modelEffortSetting(out)?.options.map((o) => o.value)).toEqual(["", "low", "high", "ultracode"])
  })

  it("offers ultracode on a model with no variants", () => {
    const out = withUltracodeEffort(model([]), { on: false, set: vi.fn() })
    expect(modelEffortSetting(out)?.options.map((o) => o.value)).toEqual(["", "ultracode"])
  })

  it("leaves other harnesses and unwired controls alone", () => {
    const other = { ...model(["low"]), harness: "codex" as const }
    expect(withUltracodeEffort(other, { on: true, set: vi.fn() })).toBe(other)
    expect(withUltracodeEffort(model(["low"]), undefined).settings?.[0]?.options).toHaveLength(2)
  })
})

describe("ultracodeValues", () => {
  it("shows ultracode as the selected effort only while the session mode is on", () => {
    const m = withUltracodeEffort(model(["low"]), { on: true, set: vi.fn() })
    expect(ultracodeValues(m, { variant: "low" }, { on: true, set: vi.fn() })).toEqual({ variant: "ultracode" })
    expect(ultracodeValues(m, { variant: "low" }, { on: false, set: vi.fn() })).toEqual({ variant: "low" })
  })
})

describe("ultracodeSettingsChange", () => {
  it("turns the mode on without changing the stored variant", () => {
    const set = vi.fn()
    const apply = vi.fn()
    ultracodeSettingsChange({ on: false, set }, apply)({ variant: "ultracode" })
    expect(set).toHaveBeenCalledWith(true)
    expect(apply).not.toHaveBeenCalled()
  })

  it("turns the mode off and applies a normal variant", () => {
    const set = vi.fn()
    const apply = vi.fn()
    ultracodeSettingsChange({ on: true, set }, apply)({ variant: "high" })
    expect(set).toHaveBeenCalledWith(false)
    expect(apply).toHaveBeenCalledWith({ variant: "high" })
  })

  it("does not touch the mode when it is already off", () => {
    const set = vi.fn()
    const apply = vi.fn()
    ultracodeSettingsChange({ on: false, set }, apply)({ variant: "low" })
    expect(set).not.toHaveBeenCalled()
    expect(apply).toHaveBeenCalledWith({ variant: "low" })
  })
})
