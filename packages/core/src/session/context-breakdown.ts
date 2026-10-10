export * as SessionContextBreakdown from "./context-breakdown.js"

import type { ContentPart } from "@supercode/ai"
import type { Category, Info } from "@supercode/schema/session-context-breakdown"
import { Effect } from "effect"
import { Database } from "../database/database.js"
import { Mcp } from "../mcp/index.js"
import { McpTool } from "../tool/mcp.js"
import { Token } from "../util/token.js"
import { SessionCompaction } from "./compaction.js"
import { SessionContext } from "./context.js"
import { SessionHistory } from "./history.js"
import type { SessionMessage } from "./message.js"
import { SessionModelRequest } from "./model-request.js"
import { SessionProviderContext } from "./provider-context.js"
import type { SessionRunnerModel } from "./runner/model.js"
import { toLLMMessages } from "./runner/to-llm-message.js"
import type { SessionSchema } from "./schema.js"

const ORDER: ReadonlyArray<Category> = [
  "system",
  "instructions",
  "skills",
  "conversation",
  "tool_results",
  "compaction",
  "tools",
  "mcp",
  "other",
]

/**
 * What the Session's next model request holds, by category. It selects instructions, tools, and history the way
 * the runner does, but stays read-only: a pending instruction update is previewed rather than admitted, and request
 * hooks are not run because they may have side effects. Per-category sizes are estimates, scaled so they add up to
 * the provider's latest measured usage plus an estimate of what was added since, the same total compaction uses.
 */
export const inspect = Effect.fn("SessionContextBreakdown.inspect")(function* (sessionID: SessionSchema.ID) {
  const context = yield* SessionContext.Service
  const db = (yield* Database.Service).db
  const mcp = yield* Mcp.Service
  const selected = yield* context.select(sessionID)
  const model = yield* context.resolveModel(selected.session)
  const history = yield* SessionHistory.preview(
    db,
    sessionID,
    selected.instructions,
    SessionProviderContext.provenance(model) ?? "local",
  )
  const mcpTools = new Set((yield* mcp.tools()).map((tool) => McpTool.name(tool.server, tool.name)))
  const base = SessionModelRequest.baseTranscript({
    agent: selected.agent.info,
    model,
    tools: selected.tools,
    initial: "",
    messages: [],
  })

  const raw = new Map<Category, number>()
  const add = (category: Category, tokens: number) => raw.set(category, (raw.get(category) ?? 0) + tokens)
  base.system.forEach((part) => add("system", Token.estimate(part.text)))
  history.initialParts.forEach((part) => add(sourceCategory(part.key), Token.estimate(part.text)))
  add("instructions", Token.estimate(history.instructionUpdate))
  selected.tools.definitions.forEach((tool) =>
    add(
      mcpTools.has(tool.name) || (selected.tools.codeModeCatalog !== undefined && tool.name === "execute")
        ? "mcp"
        : "tools",
      SessionCompaction.estimateTool(tool),
    ),
  )
  history.messages.forEach((message) =>
    messageTokens(message, model, base.providerMetadataKey).forEach(([category, tokens]) => add(category, tokens)),
  )

  const prompt = SessionCompaction.estimatePrompt({
    session: selected.session,
    agent: selected.agent,
    model,
    tools: selected.tools,
    initial: history.initial,
    messages: history.messages,
  })
  const pending = Token.estimate(history.instructionUpdate)
  const total = prompt.measured + prompt.estimated + pending
  const sum = [...raw.values()].reduce((result, tokens) => result + tokens, 0)
  const first = history.messages[0]
  return {
    model: model.ref,
    limit: {
      context: Math.max(0, model.limit.context),
      ...(model.limit.input !== undefined && model.limit.input > 0 ? { input: model.limit.input } : {}),
    },
    ...(prompt.measured > 0 ? { measured: prompt.measured } : {}),
    total,
    estimated: prompt.measured === 0 || prompt.estimated + pending > 0,
    categories: ORDER.flatMap((category) => {
      const tokens = sum > 0 ? Math.round(((raw.get(category) ?? 0) * total) / sum) : 0
      return tokens > 0 ? [{ category, tokens }] : []
    }),
    ...(first?.type === "compaction" && first.status === "completed"
      ? { compaction: { messageID: first.id, reason: first.reason, time: first.time.created } }
      : {}),
  } satisfies Info
})

// Keys of the instruction sources the runner composes in `SessionContext.select`.
const sourceCategory = (key: string): Category => {
  if (key === "core/environment" || key === "core/date" || key === "core/session") return "system"
  if (
    key === "core/instructions" ||
    key === "core/goal" ||
    key === "core/workflows" ||
    key === "core/orchestration" ||
    key === "core/channels" ||
    key === "core/workflow-authoring" ||
    key === "core/ultracode" ||
    key === "core/reference-guidance" ||
    key.startsWith("api/")
  )
    return "instructions"
  if (key === "core/skill-guidance") return "skills"
  if (key === "core/mcp-guidance" || key === "core/codemode") return "mcp"
  return "other"
}

/** One history message's estimated size by category, as `toLLMMessages` sends it. */
const messageTokens = (
  message: SessionMessage.Info,
  model: SessionRunnerModel.Resolved,
  providerMetadataKey: string,
): ReadonlyArray<readonly [Category, number]> => {
  const parts = SessionModelRequest.unsupportedParts(
    toLLMMessages([message], model.ref, providerMetadataKey),
    model.capabilities,
  ).flatMap((item) => item.content)
  const all = (category: Category) =>
    [[category, parts.reduce((sum, part) => sum + SessionCompaction.estimatePart(part), 0)]] as const
  switch (message.type) {
    case "compaction":
      return all("compaction")
    case "system":
      return all("instructions")
    case "skill":
      return all("skills")
    case "synthetic":
      // Instruction files loaded on demand by `SessionInstructions` carry their paths in metadata.
      return all(message.metadata?.instruction === undefined ? "other" : "instructions")
    case "user": {
      // Activated skill text leads the user message.
      const skills = message.skills?.filter((skill) => skill.text !== undefined).length ?? 0
      return parts.map(
        (part, index) =>
          [
            index < skills ? "skills" : part.type === "text" ? "conversation" : "other",
            SessionCompaction.estimatePart(part),
          ] as const,
      )
    }
    case "assistant":
      return parts.map((part) => [partCategory(part), SessionCompaction.estimatePart(part)] as const)
    default:
      return all("other")
  }
}

const partCategory = (part: ContentPart): Category => {
  if (part.type === "text") return "conversation"
  if (part.type === "tool-call" || part.type === "tool-result") return "tool_results"
  return "other"
}
