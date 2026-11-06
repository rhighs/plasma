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
    description:
      "Most agents one workflow run executes at the same time. Defaults to min(16, CPUs - 2) for script workflows and 3 for module workflows.",
  }),
  max_tasks: PositiveInt.pipe(optional).annotate({
    description:
      "Most agents one workflow run may start in total, including retries. Defaults to 1000 for script workflows and 40 for module workflows.",
  }),
  size: Schema.Literals(["small", "medium", "large", "unrestricted"]).pipe(optional).annotate({
    description:
      "How many agents an authored dynamic workflow should aim for: small under 5, medium under 10, large under 50, unrestricted no advice. Defaults to medium.",
  }),
  stall_seconds: PositiveInt.pipe(optional).annotate({
    description:
      "How long a running task may go without observed progress before it is treated as stalled. Defaults to 300.",
  }),
  stall_attempts: PositiveInt.pipe(optional).annotate({
    description:
      "Most attempts a stalled task may reach, counting automatic restarts. A task at the limit waits for the operator. Defaults to 5.",
  }),
}).annotate({ identifier: "Config.Workflow" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
