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
  size: Schema.Literals(["small", "medium", "large", "unrestricted"])
    .pipe(optional)
    .annotate({
      description:
        "How many agents an authored dynamic workflow should aim for: small under 5, medium under 15, large under 50, unrestricted no advice. Defaults to medium.",
    }),
}).annotate({ identifier: "Config.Workflow" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
