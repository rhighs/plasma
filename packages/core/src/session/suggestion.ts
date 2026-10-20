export * as SessionSuggestion from "./suggestion.js"

import { LLMClient, LLMEvent, Message, SystemPart } from "@supercode/ai"
import type { Agent } from "@supercode/schema/agent"
import { Context, Effect, Layer, Stream } from "effect"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { AgentSettings } from "../agent-settings.js"
import { Bus } from "../bus.js"
import { llmClient } from "../effect/app-node-platform.js"
import { SessionContext } from "./context.js"
import { SessionEvent } from "./event.js"
import type { SessionRunnerModel } from "./runner/model.js"
import { SessionSchema } from "./schema.js"
import { SessionStore } from "./store.js"
import { SessionUsage } from "./usage.js"

const MAX_CONTEXT_LENGTH = 8_000
const MAX_SUGGESTION_LENGTH = 200
/** The suggestion is a prompt, not an essay: at most 25 output tokens. */
const MAX_SUGGESTION_TOKENS = 25
const SYSTEM = [
  "You suggest the user's next prompt in a coding session.",
  "Read the conversation and reply with only the next user message: one short, concrete, actionable sentence.",
  "Never answer the assistant, explain, or add quotes, labels, or prefixes.",
  `Keep it under ${MAX_SUGGESTION_TOKENS} tokens: a prompt the user could send as-is, not an explanation.`,
].join(" ")

export interface Interface {
  /** Generates a suggestion for the user's next prompt and publishes it for clients. */
  readonly generate: (sessionID: SessionSchema.ID) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/SessionSuggestion") {}

export const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const settings = yield* AgentSettings.Service
    const llm = yield* LLMClient.Service
    const context = yield* SessionContext.Service
    const store = yield* SessionStore.Service

    const attempt = Effect.fn("SessionSuggestion.attempt")(function* (input: {
      readonly session: SessionSchema.Info
      readonly agent: Agent.Info
      readonly model: SessionRunnerModel.Resolved
      readonly transcript: string
    }) {
      const chunks: string[] = []
      let failed = false
      let usage: SessionUsage.Recorded | undefined
      const recordUsage = Effect.suspend(() =>
        usage
          ? bus.publish(SessionEvent.UsageRecorded, {
              sessionID: input.session.id,
              source: "suggestion",
              ...usage,
            })
          : Effect.void,
      )
      const prepared = yield* context.request.suggestion({
        session: input.session,
        agent: input.agent.id,
        model: input.model,
        system: [SystemPart.make(SYSTEM)],
        messages: [Message.user(`Recent conversation:\n${input.transcript}`)],
      })
      if (prepared.event.result !== undefined) return prepared.event.result
      yield* llm.stream(prepared.request, prepared.options).pipe(
        Stream.runForEach((event) => {
          if (LLMEvent.is.providerError(event)) failed = true
          if (LLMEvent.is.textDelta(event)) chunks.push(event.text)
          if (LLMEvent.is.stepFinish(event)) {
            const step = SessionUsage.record(event.usage, input.model.cost)
            usage = usage ? SessionUsage.add(usage, step) : step
          }
          return Effect.void
        }),
        Effect.catchTag("AI.Error", () =>
          Effect.sync(() => {
            failed = true
          }),
        ),
        Effect.onInterrupt(() => recordUsage.pipe(Effect.asVoid)),
      )
      yield* recordUsage
      if (failed) return
      return parse(chunks.join(""))
    })

    const generate = Effect.fn("SessionSuggestion.generate")(function* (sessionID: SessionSchema.ID) {
      if ((yield* settings.value(sessionID, "prompt_suggestion")) === false) return
      const session = yield* store.get(sessionID)
      // Subagent sessions are not user-facing; only top-level conversations get suggestions.
      if (!session || session.parentID) return
      const messages = yield* store.context(sessionID).pipe(Effect.orElseSucceed(() => []))
      const recent = messages.flatMap((message) => {
        if (message.type === "user") return [`User: ${message.text.trim()}`]
        if (message.type !== "assistant") return []
        const text = message.content
          .flatMap((part) => (part.type === "text" ? [part.text.trim()] : []))
          .filter(Boolean)
          .join("\n")
        return text ? [`Assistant: ${text}`] : []
      })
      if (!recent.some((entry) => entry.startsWith("Assistant:"))) return
      const transcript = recent.join("\n\n").slice(-MAX_CONTEXT_LENGTH)
      const selection = yield* context.selectAuxiliary(session)
      if (!selection) return
      const suggestion = yield* attempt({
        session,
        agent: selection.agent,
        model: selection.selected,
        transcript,
      })
      if (!suggestion) return
      yield* bus.publish(SessionEvent.PromptSuggestion, { sessionID, suggestion })
    })
    return Service.of({ generate })
  }),
)

/** Keeps the first non-empty line and strips wrapping quotes or backticks the model adds. */
function parse(value: string) {
  const line = value
    .split("\n")
    .map((item) => item.trim())
    .find((item) => item.length > 0)
  if (!line) return
  const suggestion = line
    .replace(/^["'`]+/, "")
    .replace(/["'`]+$/, "")
    .trim()
  if (!suggestion) return
  return suggestion.length <= MAX_SUGGESTION_LENGTH
    ? suggestion
    : `${suggestion.slice(0, MAX_SUGGESTION_LENGTH - 3)}...`
}

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [AgentSettings.node, Bus.node, llmClient, SessionContext.node, SessionStore.node],
})
