import { describe, expect, test } from "bun:test"
import { LLM } from "@plasma/ai"
import { compileRequest } from "@plasma/ai/route/client"
import { Effect } from "effect"
import { Provider } from "@plasma/core/provider"

describe("Provider", () => {
  test("loads bundled native provider entrypoints", async () => {
    const packages = [
      "@plasma/ai/providers/baseten",
      "@plasma/ai/providers/cerebras",
      "@plasma/ai/providers/cloudflare-ai-gateway",
      "@plasma/ai/providers/cloudflare-workers-ai",
      "@plasma/ai/providers/deepinfra",
      "@plasma/ai/providers/deepseek",
      "@plasma/ai/providers/fireworks",
      "@plasma/ai/providers/google-vertex",
      "@plasma/ai/providers/google-vertex/gemini",
      "@plasma/ai/providers/google-vertex/chat",
      "@plasma/ai/providers/google-vertex/responses",
      "@plasma/ai/providers/google-vertex/messages",
      "@plasma/ai/providers/groq",
      "@plasma/ai/providers/mistral",
      "@plasma/ai/providers/togetherai",
    ]

    for (const specifier of packages) {
      const loaded = await Effect.runPromise(Provider.loadPackage(specifier))
      expect(loaded.model).toBeFunction()
    }
  })

  test("compiles legacy OpenCode provider entrypoints with the bundled runtime", async () => {
    const provider = await Effect.runPromise(Provider.loadPackage("@opencode/ai/providers/openai/responses"))
    const model = provider.model("gpt-5", { apiKey: "test" })
    const compiled = await Effect.runPromise(compileRequest(LLM.request({ model, prompt: "Hello" })))

    expect(Provider.packageName("@opencode/ai/providers/openai/responses")).toBe(
      "@plasma/ai/providers/openai/responses",
    )
    expect(compiled.body).toMatchObject({ model: "gpt-5", stream: true })
  })

  test("passes flat settings to native packages without Core settings", () => {
    expect(
      Provider.nativeSettings({
        apiKey: "secret",
        reasoningEffort: "high",
        chunkTimeout: 1000,
        compaction: { type: "native" },
        discover: true,
        transport: "websocket",
      }),
    ).toEqual({
      apiKey: "secret",
      reasoningEffort: "high",
    })
  })

  test("inherits shared and loose settings without provider-only policies", () => {
    expect(
      Provider.modelSettings({
        timeout: 60_000,
        chunkTimeout: 30_000,
        transport: "websocket",
        compaction: { type: "native" },
        reasoningEffort: "high",
      }),
    ).toEqual({
      compaction: { type: "native" },
      reasoningEffort: "high",
    })
  })
})
