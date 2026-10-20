import { afterEach, beforeEach, describe, expect, it } from "vitest"
import { type HarnessId } from "./session"
import {
  coerceModelPickerTab,
  defaultModelId,
  defaultSessionChoice,
  firstEnabledHarness,
  hasLiveCatalog,
  isPickerProviderVisible,
  loadDefaultModels,
  loadHiddenPickerProviders,
  loadLastModelChoice,
  loadLastModelSettings,
  loadRecentModelChoices,
  mergeModelSettings,
  modelEffortSetting,
  modelPickerTabs,
  modelsFor,
  nativeModelId,
  preferredModelId,
  preferredModelSettings,
  resetHarnessModelOverlays,
  resolveModel,
  saveDefaultModel,
  saveLastModelChoice,
  saveLastModelSettings,
  savePickerProviderVisible,
  saveRecentModelChoice,
  setHarnessModels,
  showProviderInModelPicker,
  stepModelPickerTab,
  type AgentModel,
} from "./models"
import { setProjectDefaultProvider, setProjectProviderHidden } from "./projectProviders"

const opus: AgentModel = {
  id: "claude:opus-5",
  harness: "claude",
  name: "Opus 5",
  settings: [
    {
      id: "effort",
      label: "Reasoning",
      kind: "select",
      value: "high",
      options: [
        { value: "high", label: "High" },
        { value: "xhigh", label: "Extra High" },
        { value: "max", label: "Max" },
      ],
    },
    {
      id: "fast",
      label: "Fast",
      kind: "toggle",
      value: "false",
      options: [
        { value: "true", label: "On" },
        { value: "false", label: "Off" },
      ],
    },
  ],
}

const haiku: AgentModel = {
  id: "claude:haiku-4.5",
  harness: "claude",
  name: "Haiku 4.5",
  settings: [
    {
      id: "thinking",
      label: "Thinking",
      kind: "toggle",
      value: "false",
      options: [
        { value: "true", label: "On" },
        { value: "false", label: "Off" },
      ],
    },
  ],
}

function mockLocalStorage() {
  const data = new Map<string, string>()
  const storage = {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => {
      data.set(key, value)
    },
    removeItem: (key: string) => {
      data.delete(key)
    },
    clear: () => {
      data.clear()
    },
    key: (index: number) => [...data.keys()][index] ?? null,
    get length() {
      return data.size
    },
  }
  Object.defineProperty(globalThis, "localStorage", {
    value: storage,
    configurable: true,
  })
}

afterEach(() => resetHarnessModelOverlays())

describe("model settings memory", () => {
  beforeEach(() => {
    mockLocalStorage()
    setHarnessModels("claude", [opus, haiku])
  })

  afterEach(() => {
    mockLocalStorage()
  })

  it("keeps valid current values when merging onto a model", () => {
    expect(mergeModelSettings(opus, { effort: "xhigh", fast: "true" })).toEqual({ effort: "xhigh", fast: "true" })
  })

  it("drops values the new model does not support", () => {
    expect(mergeModelSettings(haiku, { effort: "xhigh", fast: "true" })).toEqual({ thinking: "false" })
  })

  it("maps extra-high onto Claude's xhigh", () => {
    expect(mergeModelSettings(opus, { effort: "extra-high" })).toEqual({
      effort: "xhigh",
      fast: "false",
    })
  })

  it("remembers extra-high and fast across models that support them", () => {
    saveLastModelSettings({ effort: "xhigh", fast: "true" })
    expect(preferredModelSettings(opus)).toEqual({
      effort: "xhigh",
      fast: "true",
    })
    expect(preferredModelSettings(haiku)).toEqual({ thinking: "false" })
  })

  it("merges newly saved settings into previously stored ones", () => {
    saveLastModelSettings({ effort: "xhigh", fast: "true" })
    saveLastModelSettings({ thinking: "true" })
    expect(loadLastModelSettings()).toEqual({
      effort: "xhigh",
      fast: "true",
      thinking: "true",
    })
  })

  it("applies stored preferences over a session's current values", () => {
    saveLastModelSettings({ effort: "xhigh", fast: "true" })
    expect(preferredModelSettings(opus, { effort: "high", fast: "false" })).toEqual({
      effort: "xhigh",
      fast: "true",
    })
  })

  it("fill mode keeps stored preferences when the session still has defaults", () => {
    saveLastModelSettings({ effort: "xhigh", fast: "true" })
    saveLastModelSettings({ effort: "high", fast: "false" }, "fill")
    expect(loadLastModelSettings()).toEqual({
      effort: "xhigh",
      fast: "true",
    })
  })

  it("fill mode records session values that have not been stored yet", () => {
    saveLastModelSettings({ effort: "xhigh" }, "fill")
    expect(loadLastModelSettings()).toEqual({ effort: "xhigh" })
  })

  it("uses the current session when nothing has been stored yet", () => {
    expect(preferredModelSettings(opus, { effort: "xhigh", fast: "true" })).toEqual({ effort: "xhigh", fast: "true" })
  })

  it("treats a variant setting as the effort setting", () => {
    const model: AgentModel = {
      id: "claude:some-cloud/spark-1",
      harness: "claude",
      name: "Spark 1",
      nativeId: "some-cloud/spark-1",
      settings: [
        {
          id: "variant",
          label: "Variant",
          kind: "select",
          value: "medium",
          options: [
            { value: "minimal", label: "Minimal" },
            { value: "low", label: "Low" },
            { value: "medium", label: "Medium" },
            { value: "high", label: "High" },
            { value: "xhigh", label: "Extra High" },
          ],
        },
      ],
    }
    expect(modelEffortSetting(model)?.id).toBe("variant")
    expect(mergeModelSettings(model, { variant: "high" })).toEqual({
      variant: "high",
    })
  })
})

describe("provider defaults", () => {
  beforeEach(() => {
    mockLocalStorage()
  })

  afterEach(() => {
    mockLocalStorage()
  })

  it("remembers a model per provider without changing the default provider", () => {
    saveLastModelChoice("codex", "codex:gpt-5.6-sol")
    saveDefaultModel("claude", "claude:opus-5")
    saveDefaultModel("supercode", "supercode:default")
    expect(loadLastModelChoice()).toEqual({
      harness: "codex",
      model: "codex:gpt-5.6-sol",
    })
    expect(loadDefaultModels()).toEqual({
      codex: "codex:gpt-5.6-sol",
      claude: "claude:opus-5",
      supercode: "supercode:default",
    })
    expect(preferredModelId("claude")).toBe("claude:opus-5")
    expect(preferredModelId("codex")).toBe("codex:gpt-5.6-sol")
  })

  it("falls back to lastModel for the default provider when no map exists", () => {
    localStorage.setItem("supercode.lastModel", JSON.stringify({ harness: "codex", model: "codex:gpt-5.6-sol" }))
    expect(preferredModelId("codex")).toBe("codex:gpt-5.6-sol")
    expect(preferredModelId("claude")).toBe(defaultModelId("claude"))
  })

  it("uses Supercode until the server reports a saved harness ready", () => {
    saveLastModelChoice("claude", "claude:opus-5")
    expect(defaultSessionChoice()).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
  })

  it("keeps catalog defaults when nothing is saved", () => {
    expect(defaultSessionChoice()).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
  })

  it("swaps a hidden default provider for the first enabled one", () => {
    saveLastModelChoice("claude", "claude:opus-5")
    setProjectProviderHidden("/repo/a", "claude", true)
    expect(defaultSessionChoice("/repo/a")).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
    expect(defaultSessionChoice("/repo/b")).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
  })

  it("does not select a project harness until the server reports it ready", () => {
    saveLastModelChoice("claude", "claude:opus-5")
    setProjectDefaultProvider("/repo/a", "codex", "codex:gpt-5.6-sol")
    expect(defaultSessionChoice("/repo/a")).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
    expect(defaultSessionChoice("/repo/b")).toEqual({
      harness: "supercode",
      model: defaultModelId("supercode"),
    })
  })

  it("falls back to Supercode while server harness capability is unknown", () => {
    setProjectProviderHidden("/repo/a", "codex", true)
    expect(firstEnabledHarness("/repo/a", "claude")).toBe("supercode")
    expect(firstEnabledHarness("/repo/a", "codex")).toBe("supercode")
    expect(firstEnabledHarness("/repo/b", "codex")).toBe("supercode")
  })

  it("keeps the six most recently used unique models", () => {
    saveRecentModelChoice("claude", "claude:opus-5")
    saveRecentModelChoice("codex", "codex:gpt-5.6-sol")
    saveRecentModelChoice("supercode", "supercode:default")
    saveRecentModelChoice("claude", "claude:sonnet-5")
    saveRecentModelChoice("codex", "codex:gpt-5.5")
    saveRecentModelChoice("supercode", "supercode:fast")
    saveRecentModelChoice("claude", "claude:opus-5")

    expect(loadRecentModelChoices()).toEqual([
      { harness: "claude", model: "claude:opus-5" },
      { harness: "supercode", model: "supercode:fast" },
      { harness: "codex", model: "codex:gpt-5.5" },
      { harness: "claude", model: "claude:sonnet-5" },
      { harness: "supercode", model: "supercode:default" },
      { harness: "codex", model: "codex:gpt-5.6-sol" },
    ])
  })
})

describe("model picker tabs", () => {
  const available = (id: HarnessId) => id === "supercode" || id === "claude" || id === "codex"

  it("starts with favorites then installed providers", () => {
    expect(modelPickerTabs(available)).toEqual(["favorites", "supercode", "claude", "codex"])
  })

  it("wraps left and right across favorites and providers", () => {
    expect(stepModelPickerTab("favorites", 1, available)).toBe("supercode")
    expect(stepModelPickerTab("supercode", 1, available)).toBe("claude")
    expect(stepModelPickerTab("codex", 1, available)).toBe("favorites")
    expect(stepModelPickerTab("favorites", -1, available)).toBe("codex")
  })

  it("treats an unavailable current tab as the start of the list", () => {
    expect(stepModelPickerTab("supercode", 1, (id) => id === "claude")).toBe("claude")
  })

  it("falls back to favorites when the current tab is hidden", () => {
    const visible = (id: HarnessId) => id === "claude" || id === "codex"
    expect(coerceModelPickerTab("supercode", visible)).toBe("favorites")
    expect(coerceModelPickerTab("claude", visible)).toBe("claude")
    expect(coerceModelPickerTab("favorites", visible)).toBe("favorites")
  })
})

describe("picker provider visibility", () => {
  beforeEach(mockLocalStorage)
  afterEach(mockLocalStorage)

  it("shows every provider until the user hides one", () => {
    expect(loadHiddenPickerProviders()).toEqual([])
    expect(isPickerProviderVisible("codex")).toBe(true)
    savePickerProviderVisible("codex", false)
    savePickerProviderVisible("supercode", false)
    expect(isPickerProviderVisible("codex")).toBe(false)
    expect(isPickerProviderVisible("supercode")).toBe(false)
    expect(isPickerProviderVisible("claude")).toBe(true)
    expect(loadHiddenPickerProviders()).toEqual(["codex", "supercode"])
    savePickerProviderVisible("codex", true)
    expect(isPickerProviderVisible("codex")).toBe(true)
    expect(loadHiddenPickerProviders()).toEqual(["supercode"])
  })

  it("omits hidden providers even before an install probe", () => {
    savePickerProviderVisible("codex", false)
    expect(showProviderInModelPicker("codex", true, false)).toBe(false)
    expect(showProviderInModelPicker("claude", true, false)).toBe(true)
  })

  it("omits uninstalled providers after the probe, keeps them before", () => {
    expect(showProviderInModelPicker("supercode", false, false)).toBe(true)
    expect(showProviderInModelPicker("supercode", false, true)).toBe(false)
    expect(showProviderInModelPicker("supercode", true, true)).toBe(true)
  })
})

describe("server catalog overlays", () => {
  afterEach(() => {
    resetHarnessModelOverlays()
  })

  it("does not bundle external harness models", () => {
    expect(modelsFor("claude")).toEqual([])
    expect(modelsFor("codex")).toEqual([])
  })

  it("retains a saved Codex model and settings before its catalog loads", () => {
    resetHarnessModelOverlays()
    const model = resolveModel("codex", "codex:gpt-5.6-sol")
    expect(model).toMatchObject({
      id: "codex:gpt-5.6-sol",
      harness: "codex",
      name: "gpt-5.6-sol",
      nativeId: "gpt-5.6-sol",
    })
    expect(
      mergeModelSettings(model, {
        reasoningEffort: "high",
        serviceTier: "priority",
      }),
    ).toEqual({ reasoningEffort: "high", serviceTier: "priority" })
    expect(resolveModel("codex")).toMatchObject({
      id: "",
      harness: "codex",
      name: "Server-managed model",
    })
  })

  it("is empty until a managed provider catalog replaces the fallback list", () => {
    expect(hasLiveCatalog("supercode")).toBe(false)
    setHarnessModels("supercode", [
      {
        id: "supercode:openai/gpt-5",
        harness: "supercode",
        name: "GPT-5",
        nativeId: "gpt-5",
      },
    ])

    expect(hasLiveCatalog("supercode")).toBe(true)
    expect(resolveModel("supercode", "supercode:openai/gpt-5").name).toBe("GPT-5")
  })

  it("keeps an old session model readable without rewriting its native id", () => {
    const model = resolveModel("claude", "claude:legacy-model")

    expect(model).toMatchObject({
      id: "claude:legacy-model",
      harness: "claude",
      nativeId: "legacy-model",
    })
    expect(nativeModelId(model)).toBe("legacy-model")
  })
})
