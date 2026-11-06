export * as CodeView from "./code-view.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { optional, PositiveInt } from "./schema.js"
import { SessionID } from "./session-id.js"

export interface Anchor extends Schema.Schema.Type<typeof Anchor> {}
export const Anchor = Schema.Struct({
  path: Schema.String,
  line: PositiveInt.pipe(optional),
  endLine: PositiveInt.pipe(optional),
  revision: Schema.String,
}).annotate({ identifier: "CodeView.Anchor" })

export const Placement = Schema.Literals(["replace", "split"]).annotate({
  identifier: "CodeView.Placement",
})
export type Placement = typeof Placement.Type

export const Op = Schema.Union([
  Schema.Struct({
    action: Schema.Literal("open"),
    anchor: Anchor,
    placement: Placement.pipe(optional),
    focus: Schema.Boolean.pipe(optional),
  }),
  Schema.Struct({ action: Schema.Literal("close"), path: Schema.String }),
  Schema.Struct({ action: Schema.Literal("restore") }),
]).annotate({ identifier: "CodeView.Op" })
export type Op = typeof Op.Type

export const Outcome = Schema.Literals(["applied", "deferred", "rejected"]).annotate({
  identifier: "CodeView.Outcome",
})
export type Outcome = typeof Outcome.Type

export interface Ack extends Schema.Schema.Type<typeof Ack> {}
export const Ack = Schema.Struct({
  commandID: Schema.String,
  outcome: Outcome,
  reason: Schema.String.pipe(optional),
}).annotate({ identifier: "CodeView.Ack" })

const Command = ephemeral({
  type: "codeview.command",
  schema: {
    commandID: Schema.String,
    sessionID: SessionID,
    ops: Schema.Array(Op),
    reason: Schema.String.pipe(optional),
  },
})

const Acked = ephemeral({
  type: "codeview.acked",
  schema: Ack.fields,
})

export const Event = { Command, Acked, Definitions: inventory(Command, Acked) }
