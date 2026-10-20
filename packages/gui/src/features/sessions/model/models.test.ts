import { afterEach, describe, expect, it } from "vitest"
import {
  hasLiveCatalog,
  modelsFor,
  nativeModelId,
  resetHarnessModelOverlays,
  resolveModel,
  setHarnessModels,
} from "./models"

afterEach(() => resetHarnessModelOverlays())

describe("server model catalog", () => {
  it("does not bundle external harness models", () => {
    expect(modelsFor("claude")).toEqual([])
    expect(modelsFor("codex")).toEqual([])
  })

  it("uses models supplied by the server catalog", () => {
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
