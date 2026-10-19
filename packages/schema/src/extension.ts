export * as Extension from "./extension.js"

import { Schema } from "effect"

export const Permission = Schema.Literals(["fs.read", "fs.write", "network", "shell", "session"])
export type Permission = Schema.Schema.Type<typeof Permission>

export const Status = Schema.Literals(["active", "disabled", "needs-grant", "corrupt", "incompatible"])
export type Status = Schema.Schema.Type<typeof Status>

export interface Entry extends Schema.Schema.Type<typeof Entry> {}
export const Entry = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  version: Schema.String,
  description: Schema.optional(Schema.String),
  status: Status,
  enabled: Schema.Boolean,
  pinned: Schema.Boolean,
  requested: Schema.Array(Permission),
  grants: Schema.Array(Permission),
}).annotate({ identifier: "Extension.Entry" })

export interface Enabled extends Schema.Schema.Type<typeof Enabled> {}
export const Enabled = Schema.Struct({ enabled: Schema.Boolean }).annotate({ identifier: "Extension.Enabled" })

export interface Permissions extends Schema.Schema.Type<typeof Permissions> {}
export const Permissions = Schema.Struct({ permissions: Schema.Array(Permission) }).annotate({
  identifier: "Extension.Permissions",
})
