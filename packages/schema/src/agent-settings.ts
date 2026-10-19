export * as AgentSettings from "./agent-settings.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { NonNegativeInt } from "./schema.js"
import { SessionID } from "./session-id.js"

export const Scope = Schema.Literals(["user", "project", "session"])
export type Scope = typeof Scope.Type

export const Apply = Schema.Literals(["applied-now", "next-turn", "restart-required"])
export type Apply = typeof Apply.Type

export const Cause = Schema.Literals(["patch", "rollback"])
export type Cause = typeof Cause.Type

const Updated = ephemeral({
  type: "settings.updated",
  schema: { sessionID: SessionID, revision: NonNegativeInt, keys: Schema.Array(Schema.String), cause: Cause },
})

export const Event = { Updated, Definitions: inventory(Updated) }
