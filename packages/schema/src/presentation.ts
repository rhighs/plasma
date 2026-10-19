export * as Presentation from "./presentation.js"

import { Schema } from "effect"
import { NonNegativeInt, optional } from "./schema.js"
import { SessionID } from "./session-id.js"

export const VERSION = 1

export const MAX_FILES = 50

export const ActionID = Schema.Literals(["open_diff"])
export type ActionID = typeof ActionID.Type

export const ClientKey = Schema.String.check(
  Schema.isPattern(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i),
)

export const Status = Schema.Literals(["pending", "completed", "failed"])
export type Status = typeof Status.Type

export const File = Schema.Struct({
  path: Schema.String.check(Schema.isMinLength(1), Schema.isMaxLength(512)),
  added: NonNegativeInt,
  removed: NonNegativeInt,
}).annotate({ identifier: "Presentation.File" })

export const Action = Schema.Struct({
  id: ActionID,
  label: Schema.String.check(Schema.isMinLength(1), Schema.isMaxLength(80)),
}).annotate({ identifier: "Presentation.Action" })

export const Card = Schema.Struct({
  kind: Schema.Literal("execution"),
  title: Schema.String.check(Schema.isMaxLength(120)),
  status: Status,
  fallback: Schema.String.check(Schema.isMaxLength(2000)),
  files: Schema.Array(File).check(Schema.isMaxLength(MAX_FILES)),
}).annotate({ identifier: "Presentation.Card" })

export interface Descriptor extends Schema.Schema.Type<typeof Descriptor> {}
export const Descriptor = Schema.Struct({
  id: Schema.String,
  version: Schema.Literal(VERSION),
  sessionID: SessionID,
  revision: NonNegativeInt,
  card: Card,
  actions: Schema.Array(Action).check(Schema.isMaxLength(4)),
  source: Schema.Struct({ kind: Schema.Literal("session"), updated: NonNegativeInt }),
}).annotate({ identifier: "Presentation.Descriptor" })

export const ActInput = Schema.Struct({
  descriptorID: Schema.String.check(Schema.isMaxLength(128)),
  version: NonNegativeInt,
  revision: NonNegativeInt,
  actionID: Schema.String.check(Schema.isMaxLength(128)),
  clientKey: ClientKey,
})
export interface ActInput extends Schema.Schema.Type<typeof ActInput> {}

export const Reason = Schema.Literals(["stale", "unknown_descriptor", "unsupported_version", "unknown_action"])
export type Reason = typeof Reason.Type

export interface Outcome extends Schema.Schema.Type<typeof Outcome> {}
export const Outcome = Schema.Struct({
  status: Schema.Literals(["completed", "rejected"]),
  reason: optional(Reason),
  revision: NonNegativeInt,
  duplicate: Schema.Boolean,
  navigation: optional(Schema.Struct({ type: Schema.Literal("diff"), sessionID: SessionID })),
}).annotate({ identifier: "Presentation.Outcome" })
