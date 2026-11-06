export * as Aclp from "./aclp.js"

import { Schema } from "effect"
import { optional } from "./schema.js"

export const State = Schema.Literals(["idle", "connected", "failed"]).annotate({ identifier: "Aclp.State" })

export const Provider = Schema.Struct({
  id: Schema.String,
  enabled: Schema.Boolean,
  required: Schema.Boolean,
  command: Schema.Array(Schema.String),
  env_keys: Schema.Array(Schema.String),
  max_tokens: Schema.Int,
  max_items: Schema.Int,
  timeout_ms: Schema.Int,
  events: Schema.Array(Schema.String),
  input_fields: Schema.Array(Schema.String),
  profiles: Schema.Array(Schema.String).pipe(optional),
  state: State,
  items: Schema.Int.pipe(optional),
  error: Schema.String.pipe(optional),
}).annotate({ identifier: "Aclp.Provider" })
export type Provider = typeof Provider.Type
