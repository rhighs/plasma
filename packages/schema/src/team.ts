export * as Team from "./team.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { ascending } from "./identifier.js"
import { statics } from "./schema.js"
import { SessionID } from "./session-id.js"

const IDSchema = Schema.String.check(Schema.isStartsWith("team_")).pipe(Schema.brand("Team.ID"))

export const ID = IDSchema.pipe(
  statics((schema: typeof IDSchema) => ({ create: (id?: string) => schema.make(id ?? "team_" + ascending()) })),
)
export type ID = typeof ID.Type

export const Member = Schema.Struct({
  name: Schema.String,
  sessionID: SessionID,
  agent: Schema.String,
}).annotate({ identifier: "Team.Member" })
export interface Member extends Schema.Schema.Type<typeof Member> {}

/** A lead Session and named participant Sessions that share the team's tasks and message each other by name. */
export const Info = Schema.Struct({
  id: ID,
  name: Schema.String,
  leadSessionID: SessionID,
  members: Schema.Array(Member),
  time: Schema.Struct({ created: Schema.Number, updated: Schema.Number }),
}).annotate({ identifier: "Team.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

const Updated = ephemeral({ type: "team.updated", schema: { team: Info } })

export const Event = { Updated, Definitions: inventory(Updated) }
