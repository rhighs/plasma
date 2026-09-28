export * as ConfigGoal from "./goal.js"

import { Schema } from "effect"
import { optional } from "../schema.js"

export const Info = Schema.Struct({
  auto_continue: Schema.Boolean.pipe(optional).annotate({
    description:
      "Queue a bounded number of automatic 'keep working toward the goal' prompts after each run while a goal is active. Defaults to false; workflows are the intended way to drive multi-step work.",
  }),
  auto_complete: Schema.Boolean.pipe(optional).annotate({
    description:
      "Mark the goal completed once every acceptance criterion has evidence that it is met. Defaults to false: only you complete a goal.",
  }),
}).annotate({ identifier: "Config.Goal" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
