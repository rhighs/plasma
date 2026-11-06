export * as ReloadState from "./reload-state"

import { Schema } from "effect"

export const Location = Schema.Struct({
  directory: Schema.String,
  workspaceID: Schema.optional(Schema.String),
})

export const Intent = Schema.Union([
  Schema.Struct({ type: Schema.Literal("home"), location: Location }),
  Schema.Struct({ type: Schema.Literal("session"), sessionID: Schema.String }),
])

export const Startup = Schema.Struct({
  routeConsumed: Schema.Boolean,
  promptConsumed: Schema.Boolean,
  promptID: Schema.optional(Schema.String),
})

export const State = Schema.Struct({
  intent: Intent,
  startup: Startup,
})

export type TuiReloadIntent = Schema.Schema.Type<typeof Intent>
export type TuiReloadStartup = Schema.Schema.Type<typeof Startup>
export type TuiReloadState = Schema.Schema.Type<typeof State>

export const Handoff = Schema.Struct({
  fingerprint: Schema.String,
  state: Schema.optional(State),
})

export type SelfReloadHandoff = Schema.Schema.Type<typeof Handoff>

const decodeState = Schema.decodeUnknownOption(State)
const decodeStateJson = Schema.decodeUnknownOption(Schema.fromJsonString(State))

export function decodeStateValue(value: unknown) {
  return decodeState(value)
}

export function decodeStateText(text: string) {
  return decodeStateJson(text)
}
