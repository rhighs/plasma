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
  items: Schema.Array(
    Schema.Struct({
      category: Category,
      label: Schema.String.annotate({
        description: "What the entry is: an instruction source key, a tool name, or a history message type.",
      }),
      source: Schema.String.pipe(optional).annotate({
        description: "Provenance: the MCP server that supplied a tool definition.",
      }),
      tokens: NonNegativeInt,
    }),
  ).annotate({
    description:
      "What enters the next request, entry by entry, on the same scale as `categories`; history messages are grouped by type.",
  }),
  omitted: Schema.Array(
    Schema.Struct({
      server: Schema.String,
      status: Schema.Literals(["pending", "disabled", "failed", "needs_auth"]),
      error: Schema.String.pipe(optional),
    }),
  ).annotate({
    description: "MCP servers that are not connected, so none of their tools or guidance are in the request.",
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
