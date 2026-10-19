import { describe, expect, test } from "bun:test"
import { LLM } from "@supercode/ai"
import { compileRequest } from "@supercode/ai/route/client"
import { Effect } from "effect"
import { Provider } from "@supercode/core/provider"

describe("Provider", () => {
  test("loads bundled native provider entrypoints", async () => {
    const packages = [
      "@supercode/ai/providers/baseten",
      "@supercode/ai/providers/cerebras",
      "@supercode/ai/providers/cloudflare-ai-gateway",
      "@supercode/ai/providers/cloudflare-workers-ai",
      "@supercode/ai/providers/deepinfra",
      "@supercode/ai/providers/deepseek",
      "@supercode/ai/providers/fireworks",
      "@supercode/ai/providers/google-vertex",
      "@supercode/ai/providers/google-vertex/gemini",
      "@supercode/ai/providers/google-vertex/chat",
      "@supercode/ai/providers/google-vertex/responses",
      "@supercode/ai/providers/google-vertex/messages",
      "@supercode/ai/providers/groq",
      "@supercode/ai/providers/mistral",
      "@supercode/ai/providers/togetherai",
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
      "@supercode/ai/providers/openai/responses",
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
