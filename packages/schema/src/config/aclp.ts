export * as ConfigACLP from "./aclp.js"

import { Schema } from "effect"
import { PositiveInt, optional } from "../schema.js"

export const InputField = Schema.Literals([
  "current_task",
  "message_text",
  "tool_name",
  "tool_arguments",
  "tool_result",
  "tool_call_ids",
  "compaction_summary",
])
export type InputField = typeof InputField.Type

export const Event = Schema.Literals([
  "session.started",
  "message.received",
  "tool.started",
  "tool.completed",
  "context.compacted",
  "session.ended",
])
export type Event = typeof Event.Type

export const profiles = (provider: { readonly events?: ReadonlyArray<string> }) =>
  provider.events?.length ? (["changes-v1", "events-v1"] as const) : (["changes-v1"] as const)

export class Provider extends Schema.Class<Provider>("Config.ACLP.Provider")({
  command: Schema.String.pipe(Schema.Array, Schema.check(Schema.isMinLength(1))).annotate({
    description: "Command and arguments that start the provider over stdio",
  }),
  env: Schema.Record(Schema.String, Schema.String).pipe(optional).annotate({
    description: "Environment variables passed to the provider process",
  }),
  input_fields: InputField.pipe(Schema.Array, optional).annotate({
    description: "Session input the provider may read. Nothing is shared by default.",
  }),
  events: Event.pipe(Schema.Array, optional).annotate({
    description: "Session events sent to the provider. None are sent by default. Tool results are never sent.",
  }),
  max_tokens: PositiveInt.pipe(optional).annotate({
    description: "Estimated token budget for this provider's context per model request (default: 2000)",
  }),
  max_items: PositiveInt.pipe(optional).annotate({
    description: "Maximum context items kept per model request (default: 8)",
  }),
  timeout_ms: PositiveInt.pipe(optional).annotate({
    description: "Time allowed for the provider to resolve before each model request (default: 5000)",
  }),
  required: Schema.Boolean.pipe(optional).annotate({
    description: "Fail the step when this provider cannot resolve. Otherwise it is skipped.",
  }),
  enabled: Schema.Boolean.pipe(optional),
}) {}

export class Info extends Schema.Class<Info>("Config.ACLP")({
  providers: Schema.Record(Schema.String, Provider).pipe(optional),
}) {}
