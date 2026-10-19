export * as SessionNativeImport from "./session-native-import.js"

import { Schema } from "effect"
import { optional } from "./schema.js"
import { SessionID } from "./session-id.js"

export const Source = Schema.Literals(["claude", "codex"]).annotate({ identifier: "SessionNativeImport.Source" })
export type Source = typeof Source.Type

export const Capabilities = Schema.Struct({
  nativeResume: Schema.Literal(false),
  contextHandoff: Schema.Literal(true),
}).annotate({ identifier: "SessionNativeImport.Capabilities" })
export type Capabilities = typeof Capabilities.Type

export const Preview = Schema.Struct({
  source: Source,
  sourceID: Schema.String,
  title: Schema.String.pipe(optional),
  directory: Schema.String.pipe(optional),
  messages: Schema.Finite,
  bytes: Schema.Finite,
  created: Schema.Finite.pipe(optional),
  updated: Schema.Finite.pipe(optional),
  omitted: Schema.Struct({ tools: Schema.Finite, attachments: Schema.Finite }),
  capabilities: Capabilities,
  sessionID: SessionID.pipe(optional),
}).annotate({ identifier: "SessionNativeImport.Preview" })
export type Preview = typeof Preview.Type
