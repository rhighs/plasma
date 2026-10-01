import { describe, expect, test } from "bun:test"
import { Instructions } from "@supercode/core/instructions/index"
import { SessionGoal } from "@supercode/core/session/goal"
import { SessionSchema } from "@supercode/core/session/schema"
import { AbsolutePath } from "@supercode/core/schema"
import { Project } from "@supercode/core/project"
import { Money } from "@supercode/schema/money"
import { DateTime, Effect } from "effect"

const session = (goal: SessionSchema.Metadata[string], parentID?: SessionSchema.ID): SessionSchema.Info => ({
  id: SessionSchema.ID.make("ses_goal"),
  parentID,
  projectID: Project.ID.global,
  cost: Money.USD.zero,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: DateTime.makeUnsafe(0), updated: DateTime.makeUnsafe(0) },
  location: { directory: AbsolutePath.make("/project") },
  metadata: { theme: "dark", goal },
})

const rendered = (info: SessionSchema.Info) => {
  const [source] = SessionGoal.instructions(info)
  if (!source) return undefined
  const value = Effect.runSync(source.read)
  return value === Instructions.removed || value === Instructions.unavailable ? undefined : source.initial(value)
}

describe("SessionGoal.instructions", () => {
  test("renders an active goal with its acceptance criteria", () => {
    const text = rendered(session({ text: "Ship it", status: "active", acceptance: ["tests pass"] }))
    expect(text).toContain("Ship it")
    expect(text).toContain("- tests pass")
    expect(text).toContain("record met evidence for each")
    expect(text).toContain("GOAL COMPLETE")
  })

  test("leaves paused, completed, and malformed goals, and subagent sessions, out of the instructions", () => {
    expect(rendered(session({ text: "Ship it", status: "paused" }))).toBeUndefined()
    expect(rendered(session({ text: "Ship it", status: "completed" }))).toBeUndefined()
    expect(rendered(session({ text: "Ship it", status: "someday" }))).toBeUndefined()
    expect(
      SessionGoal.instructions(session({ text: "Ship it", status: "active" }, SessionSchema.ID.make("ses_parent"))),
    ).toEqual([])
  })
})
