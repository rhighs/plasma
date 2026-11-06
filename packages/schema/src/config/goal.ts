export * as ConfigGoal from "./goal.js"

import { Schema } from "effect"
import { optional } from "../schema.js"

export const Info = Schema.Struct({
  auto_continue: Schema.Boolean.pipe(optional).annotate({
    description:
      "Keep the session going while a goal is active: after each successful run, a bounded 'keep working toward the goal' prompt starts the next turn. Defaults to true; set false to drive the work yourself. Skips a turn while background work is still running, and stops when the agent claims completion, when every acceptance criterion has met evidence, or when the allowance is spent.",
  }),
  auto_complete: Schema.Boolean.pipe(optional).annotate({
    description:
      "Mark the goal completed automatically once every acceptance criterion has evidence that it is met. Defaults to false: the loop stops once every criterion is met, and the goal completes when the agent ends its reply with GOAL COMPLETE or calls the goal tool's complete action.",
  }),
}).annotate({ identifier: "Config.Goal" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
