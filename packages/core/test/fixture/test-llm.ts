import { LanguageModel } from "@plasma/ai"
import { LLMClient } from "@plasma/ai/route/client"
import { OpenAIChat } from "@plasma/ai/protocols"
import { TestLLM } from "@plasma/ai/testing"
import { Global } from "@plasma/util/global"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Context, Effect, Layer } from "effect"
import { LayerNodePlatform } from "../../src/effect/app-node-platform.js"
import { SessionRunnerModel } from "../../src/session/runner/model.js"
import { tempGlobalLayer } from "./global"

export interface TestLLMOptions {
  /** Requests whose transcript contains any marker never produce output, so their child stays running. */
  readonly hang?: ReadonlyArray<string>
  /** Input tokens reported by completing replies, which is what a usage assertion counts. */
  readonly inputTokens?: number
}

/**
 * A TestLLM-backed provider and a model resolver that accepts anything. Requests named by `hang` never finish;
 * the rest reply with text and usage, so a caller can exercise both a running child and a settled one.
 */
export const withTestLLM = (options: TestLLMOptions = {}) =>
  Effect.gen(function* () {
    const layer = TestLLM.testLayer({
      fallback: TestLLM.text("done", "done"),
    })
    const context = yield* Layer.build(layer)
    const llm = Context.get(context, TestLLM.Test)
    const markers = options.hang ?? []
    yield* llm.serve((request) =>
      markers.some((marker) => JSON.stringify(request.messages).includes(marker))
        ? TestLLM.hangAfter()
        : TestLLM.textWithUsage("done", "done", options.inputTokens ?? 100),
    )
    const replacements: LayerNode.Replacements = [
      Global.node.replace(tempGlobalLayer),
      LayerNodePlatform.llmClient.replace(Layer.succeed(LLMClient.Service, Context.get(context, LLMClient.Service))),
      SessionRunnerModel.node.replace(
        Layer.succeed(SessionRunnerModel.Service, {
          resolve: () =>
            Effect.succeed(
              SessionRunnerModel.resolved(
                LanguageModel.make({ id: "child", provider: "test", route: OpenAIChat.route }),
                {
                  capabilities: { tools: true, input: ["text"], output: ["text"] },
                  cost: [],
                  limit: { context: 200_000, output: 32_000 },
                },
              ),
            ),
        }),
      ),
    ]
    return { llm, replacements }
  })
