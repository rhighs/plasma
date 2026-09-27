export * as SessionContextBreakdown from "./session-context-breakdown.js"

import { Schema } from "effect"
import { Model } from "./model.js"
import { DateTimeUtcFromMillis, NonNegativeInt, optional } from "./schema.js"
import { SessionMessage } from "./session-message.js"

export const Category = Schema.Literals([
  "system",
  "instructions",
  "skills",
  "conversation",
  "tool_results",
  "compaction",
  "tools",
  "mcp",
  "other",
]).annotate({
  identifier: "SessionContextBreakdown.Category",
  description:
    "system: agent system prompt and built-in environment context. instructions: instruction files, API instruction entries, and instruction updates. skills: skill guidance and activated skills. conversation: user and assistant text. tool_results: tool calls and their results. compaction: the latest compaction checkpoint. tools: built-in tool definitions. mcp: MCP tool definitions, MCP server guidance, and the Code Mode catalog. other: everything else, such as reasoning, media, and synthetic notices.",
})
export type Category = typeof Category.Type

export const Info = Schema.Struct({
  model: Model.Ref,
  limit: Schema.Struct({
    context: NonNegativeInt,
    input: NonNegativeInt.pipe(optional),
  }).annotate({ description: "The model's catalog limits; 0 means unknown." }),
  measured: NonNegativeInt.pipe(optional).annotate({
    description:
      "Tokens the provider reported for the latest measured response in the active context, prompt and output included.",
  }),
  total: NonNegativeInt.annotate({
    description: "Size of the next request: `measured` plus an estimate of everything added since.",
  }),
  estimated: Schema.Boolean.annotate({ description: "Whether `total` includes an estimate." }),
  categories: Schema.Array(Schema.Struct({ category: Category, tokens: NonNegativeInt })).annotate({
    description:
      "Estimated share of `total` per category: characters over four per part, scaled so the categories add up to `total`.",
  }),
  compaction: Schema.Struct({
    messageID: SessionMessage.ID,
    reason: Schema.Literals(["auto", "manual"]),
    time: DateTimeUtcFromMillis,
  })
    .pipe(optional)
    .annotate({ description: "The latest completed compaction; the active context starts at it." }),
}).annotate({ identifier: "SessionContextBreakdown.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
