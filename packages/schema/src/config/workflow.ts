export * as ConfigWorkflow from "./workflow.js"

import { Schema } from "effect"
import { PositiveInt, optional } from "../schema.js"

export const Info = Schema.Struct({
  verify: Schema.Array(Schema.Trim.pipe(Schema.check(Schema.isNonEmpty())))
    .pipe(optional)
    .annotate({
      description:
        "Verification commands workflows run as gates (for example tests, typecheck and lint). Ultra uses them before trusting a model's suggestion.",
    }),
  max_parallel: PositiveInt.pipe(optional).annotate({
    description: "Most tasks one workflow run executes at the same time. Defaults to 3.",
  }),
  max_tasks: PositiveInt.pipe(optional).annotate({
    description: "Most tasks one workflow run may start in total, including retries. Defaults to 40.",
  }),
}).annotate({ identifier: "Config.Workflow" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
