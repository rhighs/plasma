export * as ConfigHarness from "./harness.js"

import { Schema } from "effect"
import { Harness } from "../harness.js"
import { optional } from "../schema.js"

export const Provider = Harness.Provider
export type Provider = typeof Provider.Type

/**
 * Declarative launch selection only. Authentication material and inherited
 * process environment remain server-local and are never configuration values.
 */
export const ProviderConfig = Schema.Struct({
  enabled: Schema.Boolean.pipe(optional),
  executable: Schema.String.pipe(optional),
  profile: Schema.String.pipe(optional),
}).annotate({ identifier: "Config.Harness.Provider" })
export type ProviderConfig = typeof ProviderConfig.Type

export const Info = Schema.Struct({
  enabled: Schema.Boolean.pipe(optional),
  default: Harness.Provider.pipe(optional),
  providers: Schema.Struct({
    codex: ProviderConfig.pipe(optional),
    claude: ProviderConfig.pipe(optional),
  }).pipe(optional),
}).annotate({ identifier: "Config.Harness" })
export type Info = typeof Info.Type
