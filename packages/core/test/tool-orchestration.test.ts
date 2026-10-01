import { describe, expect } from "bun:test"
import { mkdirSync, writeFileSync } from "fs"
import path from "path"
import { Effect, Schedule } from "effect"
import { fromMetadata } from "@supercode/schema/session-goal"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Tool } from "@supercode/core/tool"
import { OrchestrationTools } from "@supercode/core/tool/plugin/orchestration"
import { WorkflowTool } from "@supercode/core/tool/plugin/workflow"
import { testEffect } from "./lib/effect"
import { executeTool, registerToolPlugin, toolIdentity } from "./lib/tool"
import { PluginTestLayer } from "./plugin/fixture"

const it = testEffect(PluginTestLayer)

const SCRIPT = `
export default {
  description: "quick test workflow",
  async run(ctx) {
    ctx.phase("Only")
    return await ctx.step("value", async () => ctx.input)
  },
}
`

const SLOW = `
export default async (ctx) => {
  ctx.phase("Wait")
  await ctx.shell("sleep 30", { id: "wait" })
}
`

const text = (res: { readonly content?: ReadonlyArray<Tool.Content> }) =>
  (res.content ?? []).flatMap((part) => (part.type === "text" ? [part.text] : [])).join("\n")

const setup = Effect.gen(function* () {
  const location = yield* Location.Service
  const sessions = yield* Session.Service
  const session = yield* sessions.create({ location: Location.Ref.make({ directory: location.directory }) })
  const registry = yield* Tool.Service
  let n = 0
  const run = (sessionID: Session.ID, name: string, input: Record<string, unknown>) =>
    executeTool(registry, {
      sessionID,
      ...toolIdentity,
      call: { type: "tool-call", id: `call-${name}-${n++}`, name, input },
    })
  return { dir: AbsolutePath.make(location.directory), sessions, session, run }
})

describe("orchestration tools", () => {
  it.live("goal sets, amends, records evidence, pauses, resumes and clears the session goal", () =>
    Effect.gen(function* () {
      yield* registerToolPlugin(OrchestrationTools.Plugin)
      const { sessions, session, run } = yield* setup
      const goal = Effect.map(sessions.get(session.id), (item) => fromMetadata(item.metadata))

      expect(text(yield* run(session.id, "goal", { action: "get" }))).toBe("No goal is set.")
      expect((yield* run(session.id, "goal", { action: "pause" })).status).toBe("error")

      yield* run(session.id, "goal", { action: "set", text: "Ship login", criteria: ["tests pass"] })
      expect(yield* goal).toEqual({ text: "Ship login", status: "active", acceptance: ["tests pass"] })

      yield* run(session.id, "goal", { action: "accept", criterion: "docs updated" })
      const missing = yield* run(session.id, "goal", { action: "complete" })
      expect(missing.status).toBe("error")
      expect(missing.error?.message).toContain("tests pass")
      expect(missing.error?.message).toContain("docs updated")
      const recorded = yield* run(session.id, "goal", {
        action: "evidence",
        criterion: "tests pass",
        status: "met",
        evidence: "bun test: 12 pass",
      })
      expect(recorded.status).toBe("completed")
      expect(
        (yield* run(session.id, "goal", { action: "evidence", criterion: "nope", status: "met", evidence: "x" }))
          .status,
      ).toBe("error")
      const shown = text(yield* run(session.id, "goal", { action: "get" }))
      expect(shown).toContain("Goal [active]: Ship login")
      expect(shown).toContain("- tests pass: met (bun test: 12 pass)")
      expect(shown).toContain("- docs updated: no evidence yet")
      const incomplete = yield* run(session.id, "goal", { action: "complete" })
      expect(incomplete.status).toBe("error")
      expect(incomplete.error?.message).toContain("docs updated")

      yield* run(session.id, "goal", {
        action: "evidence",
        criterion: "docs updated",
        status: "met",
        evidence: "README checked",
      })
      expect((yield* run(session.id, "goal", { action: "complete" })).status).toBe("completed")
      expect((yield* goal)?.status).toBe("completed")
      expect((yield* goal)?.evidence?.["docs updated"]?.evidence).toBe("README checked")
      yield* run(session.id, "goal", { action: "resume" })
      expect((yield* goal)?.status).toBe("active")
      expect((yield* goal)?.evidence?.["docs updated"]?.status).toBe("met")

      yield* run(session.id, "goal", { action: "pause" })
      expect((yield* goal)?.status).toBe("paused")
      yield* run(session.id, "goal", { action: "resume" })
      expect((yield* goal)?.status).toBe("active")

      const child = yield* sessions.create({ parentID: session.id })
      expect((yield* run(child.id, "goal", { action: "clear" })).status).toBe("error")
      expect(text(yield* run(child.id, "goal", { action: "get" }))).toContain("Ship login")

      yield* run(session.id, "goal", { action: "clear" })
      expect(yield* goal).toBeUndefined()

      yield* run(session.id, "goal", { action: "set", text: "No criteria" })
      expect((yield* run(session.id, "goal", { action: "complete" })).error?.message).toContain(
        "add acceptance criteria first",
      )
    }),
  )

  it.live("tasklist cancels a task", () =>
    Effect.gen(function* () {
      yield* registerToolPlugin(OrchestrationTools.Plugin)
      const { session, run } = yield* setup
      const created = text(yield* run(session.id, "tasklist", { action: "create", title: "Draft" }))
      const id = created.split(" ")[0]
      expect(text(yield* run(session.id, "tasklist", { action: "cancel", id }))).toContain("[cancelled] Draft")
    }),
  )

  it.live("workflow lists, starts, reports and cancels runs linked to the calling session", () =>
    Effect.gen(function* () {
      yield* registerToolPlugin(WorkflowTool.Plugin)
      const { dir, sessions, session, run } = yield* setup
      mkdirSync(path.join(dir, ".supercode", "workflows"), { recursive: true })
      writeFileSync(path.join(dir, ".supercode", "workflows", "quick.ts"), SCRIPT)
      writeFileSync(path.join(dir, ".supercode", "workflows", "slow.ts"), SLOW)

      const listed = text(yield* run(session.id, "workflow", { action: "list" }))
      expect(listed).toContain("ultra (builtin)")
      expect(listed).toContain("quick (project): quick test workflow")

      expect((yield* run(session.id, "workflow", { action: "status" })).status).toBe("error")

      const started = yield* run(session.id, "workflow", { action: "start", name: "quick", input: "hello" })
      expect(started.status).toBe("completed")
      const id = started.output.run as string
      expect(id).toStartWith("wfr_")

      const done = yield* run(session.id, "workflow", { action: "status" }).pipe(
        Effect.repeat({ until: (res) => res.output?.status === "completed", schedule: Schedule.spaced("20 millis") }),
        Effect.timeout("20 seconds"),
      )
      expect(done.output.run).toBe(id)
      expect(text(done)).toContain(`${id} quick [completed] phase=Only`)

      const child = yield* sessions.create({ parentID: session.id })
      expect((yield* run(child.id, "workflow", { action: "start", name: "quick" })).status).toBe("error")
      expect((yield* run(child.id, "workflow", { action: "status", run: id })).output.run).toBe(id)

      const slow = (yield* run(session.id, "workflow", { action: "start", name: "slow" })).output.run as string
      const cancelled = yield* run(session.id, "workflow", { action: "cancel" })
      expect(cancelled.output).toMatchObject({ run: slow, status: "cancelled" })
      expect((yield* run(session.id, "workflow", { action: "start", name: "missing" })).status).toBe("error")
    }),
  )
})
