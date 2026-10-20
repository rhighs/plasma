export * as Csp from "./csp.js"

import { Schema } from "effect"
import { optional } from "./schema.js"

export const State = Schema.Literals(["idle", "connected", "failed"]).annotate({ identifier: "Csp.State" })

export const Provider = Schema.Struct({
  id: Schema.String,
  enabled: Schema.Boolean,
  required: Schema.Boolean,
  command: Schema.Array(Schema.String),
  env_keys: Schema.Array(Schema.String),
  max_tokens: Schema.Int,
  max_items: Schema.Int,
  timeout_ms: Schema.Int,
  state: State,
  items: Schema.Int.pipe(optional),
  error: Schema.String.pipe(optional),
}).annotate({ identifier: "Csp.Provider" })
export type Provider = typeof Provider.Type
