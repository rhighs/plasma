export * as Lsp from "./lsp.js"

import { Schema } from "effect"
import { optional, PositiveInt } from "./schema.js"

export const Operation = Schema.Literals(["definition", "references", "symbols"]).annotate({
  identifier: "Lsp.Operation",
})
export type Operation = typeof Operation.Type

export interface Item extends Schema.Schema.Type<typeof Item> {}
export const Item = Schema.Struct({
  path: Schema.String,
  line: PositiveInt,
  character: PositiveInt,
  name: Schema.String.pipe(optional),
  text: Schema.String.pipe(optional),
}).annotate({ identifier: "Lsp.Item" })

export interface Result extends Schema.Schema.Type<typeof Result> {}
export const Result = Schema.Struct({
  backend: Schema.Literals(["lsp", "text"]),
  semantic: Schema.Boolean,
  server: Schema.String.pipe(optional),
  revision: Schema.String,
  reason: Schema.String.pipe(optional),
  items: Schema.Array(Item),
}).annotate({ identifier: "Lsp.Result" })

export interface Capability extends Schema.Schema.Type<typeof Capability> {}
export const Capability = Schema.Struct({
  definition: Schema.Boolean,
  references: Schema.Boolean,
  symbols: Schema.Boolean,
  server: Schema.String.pipe(optional),
}).annotate({ identifier: "Lsp.Capability" })

export interface Query extends Schema.Schema.Type<typeof Query> {}
export const Query = Schema.Struct({
  op: Operation,
  file: Schema.String,
  line: PositiveInt,
  character: PositiveInt,
  revision: Schema.String.pipe(optional),
  text: Schema.String.pipe(optional),
}).annotate({ identifier: "Lsp.Query" })
