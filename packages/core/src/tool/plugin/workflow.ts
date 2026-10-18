export * as WorkflowTool from "./workflow.js"

import { ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import { Effect, Schema } from "effect"
import { Permission } from "../../permission.js"
import { Session } from "../../session.js"
import type { SessionSchema } from "../../session/schema.js"
import { Workflow } from "../../workflow.js"

export const name = "workflow"

export const Input = Schema.Struct({
  action: Schema.Literals(["list", "start", "status", "cancel", "save"]),
  name: Schema.optionalKey(Schema.String).annotate({
    description:
      "start: an existing workflow to run, as named by list. save: the name to save the script under; defaults to the run's name.",
  }),
  script: Schema.optionalKey(Schema.String).annotate({
    description:
      "start: full module source for a dynamic workflow you write for this task. Use it when the task needs many agents or the user says ultracode.",
  }),
  path: Schema.optionalKey(Schema.String).annotate({
    description: "start: an existing script file to run as a dynamic workflow.",
  }),
  input: Schema.optionalKey(Schema.String).annotate({
    description: "start: the task for the workflow, with every detail and constraint it needs.",
  }),
  run: Schema.optionalKey(Schema.String).annotate({
    description: "status/cancel/save: a run ID. Defaults to this session's latest run.",
  }),
  scope: Schema.optionalKey(Schema.Literals(["project", "global"])).annotate({
    description:
      "save: write to .supercode/workflows in the project, or the global workflows directory. Defaults to project.",
  }),
})

const Output = Schema.Struct({
  count: Schema.Number,
  run: Schema.optionalKey(Schema.String),
  status: Schema.optionalKey(Schema.String),
})

export const description = [
  "Runs Supercode workflows: scripted multi-agent pipelines linked to this session.",
  "list: the workflows available here, built-in and project (.supercode/workflows/*.ts), with descriptions.",
  "start: runs a workflow. Pass name for an existing one, or script/path for a dynamic workflow you write for the task. It returns the run ID and runs in the background; it messages you its result, so do not duplicate its work.",
  "status: a run's status, current phase and steps. cancel: stops a run. save: copies a run's script into .supercode/workflows (project) or the global workflows directory so it can be run by name later.",
  "",
  "Authoring a dynamic workflow script:",
  "A script is a TypeScript module with a `meta` export and a default async function that receives the workflow context:",
  '  export const meta = { name: "audit-auth", description: "...", phases: [{ title: "Map" }, { title: "Verify" }] }',
  '  export default async (ctx) => { ...; return { summary: "..." } }',
  "Declare the phases you will follow; they appear in the run's UI before they start.",
  "",
  "Context calls:",
  "- ctx.task({ id?, title, prompt, agent?, model?, json?, schema?, continue?, isolation?, timeout?, optional? }) => TaskResult. One subagent with its own context window that can read and edit files and run commands. agent defaults to general; explore is read-only recon, review critiques, planner plans. model: fast | standard | strong, or provider/model#variant. json parses the reply into result.data; schema (JSON Schema) validates the reply and retries with a correction until it matches, then result.data holds the validated value. continue: an earlier TaskResult to continue that agent's session (use it for repairs). optional returns a failed result instead of failing the run.",
  "- ctx.parallel([() => ..., ...]) runs branches concurrently, bounded by workflow.max_parallel, and returns results in input order. One failing branch fails the run.",
  "- ctx.pipeline(items, stage1, stage2, ...) streams every item through the stages with no barrier between stages; each stage gets (previous, item, index). Prefer it over parallel for per-item fan-out.",
  "- ctx.phase(title), ctx.log(text): progress markers.",
  "- ctx.step(id, fn) runs fn once and replays its JSON result on resume; use it for deterministic computation.",
  "- ctx.shell(command, options?), ctx.verify({ id?, commands, proposed? }), ctx.approve({ title, message }), ctx.criterion({ text, status, evidence }), ctx.message(to, text), ctx.fail(reason).",
  "",
  "Rules:",
  "- Give every task a stable id: a resumed or retried run replays completed steps with the same id and input instead of redoing them.",
  "- Keep the orchestration deterministic (no Date.now(), Math.random() or clock reads); a replay must take the same branches.",
  "- Fan out read-only work; concurrent writers get a git worktree automatically.",
  "- Verify before reporting: have agents check each other's claims, then return one summary object.",
].join("\n")

export const phase = (steps: readonly Workflow.Step[]) => steps.filter((step) => step.kind === "phase").at(-1)?.title

const summary = (run: Workflow.Run, steps: readonly Workflow.Step[]) => {
  const cur = phase(steps)
  return [
    `${run.id} ${run.workflow} [${run.status}]${cur ? ` phase=${cur}` : ""}`,
    run.reason ? `reason: ${run.reason}` : undefined,
    run.error ? `error: ${run.error}` : undefined,
    ...steps
      .filter((step) => step.kind !== "phase" && step.kind !== "log")
      .slice(-20)
      .map((step) => `- ${step.title} [${step.state}]${step.error ? `: ${step.error}` : ""}`),
  ]
    .filter(Boolean)
    .join("\n")
}

export const Plugin = {
  id: "supercode.tool.workflow",
  effect: Effect.fn("WorkflowTool.Plugin")(function* (ctx: Context) {
    const sessions = yield* Session.Service
    const workflows = yield* Workflow.Service
    const permission = yield* Permission.Service

    const root = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
      let cur = yield* sessions.get(sessionID)
      while (cur.parentID) cur = yield* sessions.get(cur.parentID)
      return cur
    })

    const find = Effect.fnUntraced(function* (owner: SessionSchema.ID, id: string | undefined) {
      if (!id) {
        const latest = (yield* workflows.list({ sessionID: owner, limit: 1 }))[0]
        if (!latest) return yield* new ToolFailure({ message: "No workflow has run in this session." })
        return yield* workflows.get(latest.id)
      }
      if (!Schema.is(Workflow.RunID)(id)) return yield* new ToolFailure({ message: `Not a run ID: ${id}` })
      const detail = yield* workflows.get(id)
      if (detail.run.sessionID !== owner)
        return yield* new ToolFailure({ message: `Run ${id} belongs to another session.` })
      return detail
    })

    const failure = (err: unknown) =>
      err instanceof ToolFailure
        ? err
        : new ToolFailure({ message: err instanceof Error ? err.message : String(err), error: err })

    yield* ctx.tool
      .transform((editor) => {
        editor.add({
          name,
          options: { codemode: false, permission: name },
          description,
          input: Input,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              const owner = yield* root(context.sessionID)
              if (input.action === "list") {
                const defs = yield* workflows.definitions(context.sessionID)
                return {
                  output: { count: defs.length },
                  content: defs.length
                    ? defs
                        .map((def) => `${def.name} (${def.source})${def.description ? `: ${def.description}` : ""}`)
                        .join("\n")
                    : "No workflows are available.",
                }
              }
              if (input.action === "start") {
                if (owner.id !== context.sessionID)
                  return yield* new ToolFailure({ message: "Only a top-level session can start a workflow." })
                if (!input.name && !input.script && !input.path)
                  return yield* new ToolFailure({ message: "start needs a workflow name, script or path" })
                yield* permission
                  .assert({
                    action: name,
                    resources: [input.name ?? "dynamic"],
                    sessionID: context.sessionID,
                    agent: context.agent,
                    source: { type: "tool", messageID: context.messageID, id: context.id },
                  })
                  .pipe(Effect.mapError((err) => new ToolFailure({ message: "Workflow start denied", error: err })))
                const run = yield* workflows.start({
                  sessionID: context.sessionID,
                  workflow: input.name ?? "dynamic",
                  ...(input.script ? { script: input.script } : {}),
                  ...(input.path ? { path: input.path } : {}),
                  ...(input.input ? { input: input.input } : {}),
                })
                return {
                  output: { count: 1, run: run.id, status: run.status },
                  content: `Workflow ${run.workflow} started (run ${run.id}). It runs in the background and messages you its result; do not duplicate its work.`,
                }
              }
              if (input.action === "save") {
                const detail = yield* find(owner.id, input.run)
                const definition = yield* workflows.save({
                  runID: detail.run.id,
                  ...(input.name ? { name: input.name } : {}),
                  scope: input.scope ?? "project",
                })
                return {
                  output: { count: 1, run: detail.run.id, status: detail.run.status },
                  content: `Saved ${definition.name} (${definition.source}) to ${definition.path}. It can now be started by name.`,
                }
              }
              const detail = yield* find(owner.id, input.run)
              if (input.action === "cancel") {
                const run = yield* workflows.cancel(detail.run.id)
                return {
                  output: { count: 1, run: run.id, status: run.status },
                  content: `Workflow run ${run.id} is ${run.status}.`,
                }
              }
              return {
                output: { count: 1, run: detail.run.id, status: detail.run.status },
                content: summary(detail.run, detail.steps),
              }
            }).pipe(Effect.mapError(failure)),
        })
      })
      .pipe(Effect.orDie)
  }),
}
