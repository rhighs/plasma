export * as SessionGoal from "./goal.js"

import { COMPLETE, fromMetadata } from "@supercode/schema/session-goal"
import { optional } from "@supercode/schema/schema"
import { Effect, Schema } from "effect"
import { Instructions } from "../instructions/index.js"
import type { SessionSchema } from "./schema.js"

const Goal = Schema.Struct({ text: Schema.String, acceptance: Schema.Array(Schema.String).pipe(optional) })
type Goal = typeof Goal.Type

/**
 * The Session's active goal as an instruction source. Pausing, completing, or clearing the goal removes it, and
 * resuming adds it back, so the model hears about each change at the next step boundary. Subagents work on their
 * own task and do not see the goal their parent's metadata passes down.
 */
export const instructions = (session: SessionSchema.Info): Instructions.List => {
  if (session.parentID) return Instructions.empty
  const goal = fromMetadata(session.metadata)
  return Instructions.make({
    key: Instructions.Key.make("core/goal"),
    codec: Schema.toCodecJson(Goal),
    read: Effect.succeed(
      goal?.status !== "active"
        ? Instructions.removed
        : goal.acceptance?.length
          ? { text: goal.text, acceptance: goal.acceptance }
          : { text: goal.text },
    ),
    render: {
      initial: render,
      changed: (_previous, current) =>
        ["The session goal changed and replaces the previous one.", render(current)].join("\n\n"),
      removed: (previous) =>
        `The session goal "${previous.text}" is no longer active. Do not keep working toward it unless the user asks.`,
    },
  })
}

function render(goal: Goal) {
  return [
    "# Session goal",
    "The user set this goal for the session. Keep working toward it across turns until it is achieved:",
    goal.text,
    ...(goal.acceptance?.length
      ? ["Acceptance criteria:", ...goal.acceptance.map((criterion) => `- ${criterion}`)]
      : []),
    goal.acceptance?.length
      ? "When you believe the goal is achieved, verify it against every acceptance criterion, record what you found with the goal tool's evidence action, and report the evidence."
      : "When you believe the goal is achieved, verify it and report the evidence.",
    `Only the user can mark the goal complete, so do not claim it early. If you are asked to continue automatically, end your reply with a line containing only ${COMPLETE} once the goal is achieved.`,
  ].join("\n")
}
