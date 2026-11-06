import { Schema } from "effect"
import { descending } from "./identifier.js"
import { statics } from "./schema.js"

export const SessionID = Schema.String.check(
  Schema.isPattern(/^(?:pl_|sc_|ses)/, { expected: 'a string starting with "pl_", "sc_" or "ses"' }),
).pipe(
  Schema.brand("SessionID"),
  statics((schema) => {
    const create = () => schema.make("pl_" + descending())
    return {
      create,
      descending: (id?: string) => (id === undefined ? create() : schema.make(id)),
    }
  }),
)
export type SessionID = typeof SessionID.Type
