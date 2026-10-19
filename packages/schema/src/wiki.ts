export * as Wiki from "./wiki.js"

import { Schema } from "effect"
import { NonNegativeInt } from "./schema.js"

export interface Page extends Schema.Schema.Type<typeof Page> {}
export const Page = Schema.Struct({
  path: Schema.String,
  size: NonNegativeInt,
  modified: Schema.Finite,
}).annotate({ identifier: "Wiki.Page" })

export interface Index extends Schema.Schema.Type<typeof Index> {}
export const Index = Schema.Struct({
  root: Schema.String,
  pages: Schema.Array(Page),
}).annotate({ identifier: "Wiki.Index" })

export interface Content extends Schema.Schema.Type<typeof Content> {}
export const Content = Schema.Struct({
  path: Schema.String,
  content: Schema.String,
  revision: Schema.String,
  modified: Schema.Finite,
}).annotate({ identifier: "Wiki.Content" })
