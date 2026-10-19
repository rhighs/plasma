export * as SettingsTool from "./settings.js"

import type { Context } from "@supercode/plugin/effect/plugin"
import { Effect, Schema } from "effect"
import { AgentSettings } from "../../agent-settings.js"

export const name = "settings"

export const description = [
  "Read the effective harness settings for this session, or change this session's own preferences.",
  "",
  "- get: effective value of every setting with the layer it came from (session, project, user, default), whether it is writable, when a change applies, and the current revision.",
  "- patch: set or clear (null) session-scoped preferences. Pass the revision you last read as expected; a stale revision changes nothing. A rejected key changes nothing.",
  "- rollback: undo the most recent session patch. Pass the current revision as expected.",
  "",
  "Permissions, credentials, tools, MCP servers, plugins and network access are not settings and cannot be changed here.",
].join("\n")

export const Input = Schema.Struct({
  action: Schema.Literals(["get", "patch", "rollback"]),
  expected: Schema.optional(Schema.Int.annotate({ description: "Revision from the last get or change" })),
  set: Schema.optional(Schema.Record(Schema.String, Schema.NullOr(Schema.Json))),
})

export const Output = Schema.Json

export const Plugin = {
  id: "supercode.tool.settings",
  effect: Effect.fn("SettingsTool.Plugin")(function* (ctx: Context) {
    const settings = yield* AgentSettings.Service
    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name,
          options: { codemode: false },
          description,
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              if (input.action === "get") return yield* settings.read(context.sessionID)
              if (input.expected === undefined)
                return { type: "rejected", errors: [{ key: "expected", reason: "missing" }] }
              if (input.action === "rollback") return yield* settings.rollback(context.sessionID, input.expected)
              return yield* settings.patch(context.sessionID, { expected: input.expected, set: input.set ?? {} })
            }).pipe(
              Effect.map((output) => {
                const val = JSON.parse(JSON.stringify(output))
                return { output: val, content: JSON.stringify(val), metadata: {} }
              }),
            ),
        }),
      )
      .pipe(Effect.orDie)
  }),
}
