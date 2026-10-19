export * as ConfigSettings from "./settings.js"

import { Schema } from "effect"
import { Model } from "../model.js"
import { optional } from "../schema.js"
import { ConfigModel } from "./model.js"

export interface Summary extends Schema.Schema.Type<typeof Summary> {}
export const Summary = Schema.Struct({
  /** Only catalog-verified model identities; never resolved config documents. */
  model: Model.Ref.pipe(optional),
  modelSource: Schema.Literals(["configured", "default", "unavailable"]),
  /** Global selection, independent of any project override. */
  globalModel: Model.Ref.pipe(optional),
  /** A differing effective selection can come from a project or another higher-priority source. */
  globalDiffers: Schema.Boolean,
  tiers: Schema.Array(
    Schema.Struct({
      tier: ConfigModel.Tier,
      model: Model.Ref.pipe(optional),
      globalModel: Model.Ref.pipe(optional),
      globalDiffers: Schema.Boolean,
    }),
  ),
  agents: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      model: Model.Ref,
      globalModel: Model.Ref.pipe(optional),
      globalDiffers: Schema.Boolean,
    }),
  ),
}).annotate({ identifier: "ConfigSettings.Summary" })

/** A separate allowlisted mutation contract, narrower than Config.Patch. */
export interface Patch extends Schema.Schema.Type<typeof Patch> {}
export const Patch = Schema.Struct({
  model: Schema.NullOr(Model.Ref).pipe(optional),
  model_tiers: Schema.Struct({
    fast: Schema.NullOr(Model.Ref).pipe(optional),
    standard: Schema.NullOr(Model.Ref).pipe(optional),
    strong: Schema.NullOr(Model.Ref).pipe(optional),
  }).pipe(optional),
  agents: Schema.Record(Schema.String, Schema.Struct({ model: Schema.NullOr(Model.Ref) })).pipe(optional),
}).annotate({ identifier: "ConfigSettings.Patch" })
