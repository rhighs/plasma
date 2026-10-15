import { describe, expect } from "bun:test"
import { DateTime, Effect } from "effect"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Skill } from "@supercode/core/skill"
import { SkillUsage } from "@supercode/core/skill/usage"
import { testEffect } from "./lib/effect"

const it = testEffect(LayerNode.compile(SkillUsage.node))

const skill = Skill.Info.make({
  id: Skill.ID.make("effect"),
  name: Skill.Name.make("Effect"),
  description: "Use Effect",
  path: AbsolutePath.make("/skills/effect.md"),
  content: "Guidance",
})

const neverLoaded = Skill.Info.make({
  id: Skill.ID.make("unused"),
  name: Skill.Name.make("Unused"),
  path: AbsolutePath.make("/skills/unused.md"),
  content: "Unused",
})

describe("SkillUsage", () => {
  it.effect("counts loads and records the last used time, Session, and caller", () =>
    Effect.gen(function* () {
      const usage = yield* SkillUsage.Service
      yield* usage.record({ skill: skill.id, sessionID: Session.ID.make("ses_first"), caller: "tool" })
      yield* usage.record({ skill: skill.id, sessionID: Session.ID.make("ses_second"), caller: "user" })

      const [loaded, never] = yield* usage.list([skill, neverLoaded])
      expect(loaded.usage).toMatchObject({ loads: 2, lastCaller: "user", lastSessionID: "ses_second" })
      expect(DateTime.toEpochMillis(loaded.usage.lastUsedAt!)).toBeGreaterThan(0)
      // A skill that never loaded keeps a usage object with a zero count.
      expect(never.usage).toEqual({ loads: 0 })
    }),
  )

  it.effect("counts every load when Sessions record concurrently", () =>
    Effect.gen(function* () {
      const usage = yield* SkillUsage.Service
      yield* Effect.forEach(
        Array.from({ length: 8 }, (_, index) => Session.ID.make(`ses_load_${index}`)),
        (sessionID) => usage.record({ skill: skill.id, sessionID, caller: "tool" }),
        { concurrency: "unbounded", discard: true },
      )
      expect((yield* usage.list([skill]))[0].usage.loads).toBe(8)
    }),
  )
})
