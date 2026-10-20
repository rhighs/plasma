import { afterEach, describe, expect, it, vi } from "vitest"
import { resetHarnessModelOverlays, setHarnessModels } from "../../sessions/model/models"
import { discoverOrchestrationSettings } from "./orchestrationCatalog"

afterEach(() => resetHarnessModelOverlays())

describe("automatic orchestration catalog", () => {
  it("uses models that the server catalog supplied", async () => {
    setHarnessModels("supercode", [{ id: "supercode:openai/gpt-5", harness: "supercode", name: "GPT-5" }])

    const refresh = vi.fn(async () => {})
    const settings = await discoverOrchestrationSettings({
      directory: "/repo",
      refresh,
      available: (harness) => harness === "supercode",
    })

    expect(refresh).toHaveBeenCalledWith("/repo")
    expect(settings.choices).toEqual([{ harness: "supercode", model: "supercode:openai/gpt-5", name: "GPT-5" }])
    expect(settings.maxWorkers).toBe(2)
  })

  it("fails planning clearly when the server catalog has no worker models", async () => {
    await expect(discoverOrchestrationSettings({ refresh: async () => {}, available: () => false })).rejects.toThrow(
      "No worker models are available",
    )
  })
})
