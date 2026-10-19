import { Skill } from "@supercode/core/skill"
import { SkillUsage } from "@supercode/core/skill/usage"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response } from "../location"

export const SkillHandler = HttpApiBuilder.group(Api, "server.skill", (handlers) =>
  handlers
    .handle("skill.list", () =>
      catalogReady.pipe(
        Effect.andThen(
          response(
            Effect.gen(function* () {
              const skills = yield* Skill.Service
              const usage = yield* SkillUsage.Service
              return yield* usage.list(yield* skills.list())
            }),
          ),
        ),
      ),
    )
    .handle("skill.roots", () =>
      catalogReady.pipe(
        Effect.andThen(
          response(
            Effect.gen(function* () {
              const skills = yield* Skill.Service
              return yield* skills.roots()
            }),
          ),
        ),
      ),
    ),
)
