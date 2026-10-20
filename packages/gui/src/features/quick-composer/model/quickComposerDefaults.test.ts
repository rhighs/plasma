// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it } from "vitest"
import {
  loadLastModelChoice,
  resetHarnessModelOverlays,
  saveLastModelChoice,
  savePickerProviderVisible,
  setHarnessModels,
} from "../../sessions/model/models"
import type { SupercodeHarnessCapability } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  refreshServerHarnessCapabilities,
  resetServerHarnessCapabilities,
} from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import { applyQuickCatalog, initialQuickChoice, liveQuickCatalog, resolveQuickModel } from "./quickComposer"

function readyCapability(provider: "claude" | "codex"): SupercodeHarnessCapability {
  return {
    provider,
    readiness: { state: "ready" },
    lifecycle: "ready",
    actions: {
      submit: true,
      interrupt: false,
      respond: false,
      recover: false,
      retry: false,
      newRun: true,
    },
  }
}

beforeEach(async () => {
  localStorage.clear()
  resetHarnessModelOverlays()
  resetServerHarnessCapabilities()
  await refreshServerHarnessCapabilities({
    harnessCapabilities: async () => [readyCapability("claude"), readyCapability("codex")],
  })
})
afterEach(() => {
  resetHarnessModelOverlays()
  resetServerHarnessCapabilities()
})

it("uses the configured Codex default instead of the last quick-composer model", () => {
  localStorage.setItem("supercode.quickComposerHarness", "claude")
  localStorage.setItem("supercode.quickComposerModel", "claude:sonnet-5")
  saveLastModelChoice("codex", "codex:gpt-5.6-luna")
  expect(initialQuickChoice()).toEqual({
    harness: "codex",
    model: "codex:gpt-5.6-luna",
  })
})

it("rereads the Providers default when opening another quick session", () => {
  saveLastModelChoice("claude", "claude:sonnet-5")
  expect(initialQuickChoice().harness).toBe("claude")
  saveLastModelChoice("codex", "codex:gpt-5.6-luna")
  expect(initialQuickChoice()).toEqual({
    harness: "codex",
    model: "codex:gpt-5.6-luna",
  })
})

it("preserves a live-only model until its provider catalog arrives", () => {
  saveLastModelChoice("codex", "codex:gpt-5.6-luna")
  const choice = initialQuickChoice()
  expect(resolveQuickModel(choice)).toBeNull()
  setHarnessModels("codex", [
    { id: "codex:other", name: "Another model", harness: "codex" },
    { id: "codex:gpt-5.6-luna", name: "GPT-5.6-Luna", harness: "codex" },
  ])
  expect(resolveQuickModel(choice)?.id).toBe("codex:gpt-5.6-luna")
  expect(initialQuickChoice()).toEqual(choice)
})

it("keeps the configured default when its model-picker tab is hidden", () => {
  saveLastModelChoice("codex", "codex:gpt-5.6-luna")
  savePickerProviderVisible("codex", false)
  expect(initialQuickChoice()).toEqual({
    harness: "codex",
    model: "codex:gpt-5.6-luna",
  })
  // Hiding a picker tab does not change a project's available providers.
  expect(loadLastModelChoice()).toEqual({
    harness: "codex",
    model: "codex:gpt-5.6-luna",
  })
  savePickerProviderVisible("codex", true)
  expect(initialQuickChoice()).toEqual({
    harness: "codex",
    model: "codex:gpt-5.6-luna",
  })
})

it("keeps quick-composer readiness and replies scoped to the selected project", async () => {
  resetServerHarnessCapabilities()
  const source = {
    harnessCapabilities: async (directory?: string) =>
      directory === "/repo/a" ? [readyCapability("codex")] : [readyCapability("claude")],
  }
  await refreshServerHarnessCapabilities(source, "/repo/a")
  await refreshServerHarnessCapabilities(source, "/repo/b")

  const first = liveQuickCatalog("/repo/a")
  const second = liveQuickCatalog("/repo/b")

  expect(first.availableHarnesses).toContain("codex")
  expect(first.availableHarnesses).not.toContain("claude")
  expect(second.availableHarnesses).toContain("claude")
  expect(second.availableHarnesses).not.toContain("codex")
  expect(applyQuickCatalog(first, "/repo/b")).toBeNull()
})
