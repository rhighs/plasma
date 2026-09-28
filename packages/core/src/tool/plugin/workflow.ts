export * as WorkflowTool from "./workflow.js"

import { ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import { Effect, Schema } from "effect"
import { Permission } from "../../permission.js"
import { Session } from "../../session.js"
import type { SessionSchema } from "../../session/schema.js"
import { Workflow } from "../../workflow.js"
import { WorkflowLoader } from "../../workflow/loader.js"

export const name = "workflow"

export const Input = Schema.Struct({
  action: Schema.Literals(["list", "start", "status", "cancel"]),
  name: Schema.optionalKey(Schema.String).annotate({ description: "start: the workflow to run, as named by list." }),
  input: Schema.optionalKey(Schema.String).annotate({
    description: "start: the task for the workflow, with every detail and constraint it needs.",
  }),
  run: Schema.optionalKey(Schema.String).annotate({
    description: "status/cancel: a run ID. Defaults to this session's latest run.",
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
  "start: runs a workflow on a task and returns its run ID. The built-in ultra workflow plans, explores, implements, verifies and reviews; use it for multi-file or high-risk changes.",
  "status: a run's status, current phase and steps. cancel: stops a run.",
  "A running workflow works on its own and messages you its result; do not duplicate its work or poll it.",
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
                const defs = yield* workflows.definitions(context.sessionID).pipe(
                  Effect.flatMap((list) =>
                    Effect.forEach(list, (def) =>
                      def.description || !def.path
                        ? Effect.succeed(def)
                        : Effect.tryPromise(() => WorkflowLoader.load(def)).pipe(
                            Effect.map((loaded) => ({ ...def, description: loaded.description })),
                            Effect.orElseSucceed(() => def),
                          ),
                    ),
                  ),
                )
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
                if (!input.name) return yield* new ToolFailure({ message: "start needs a workflow name" })
                yield* permission
                  .assert({
                    action: name,
                    resources: [input.name],
                    sessionID: context.sessionID,
                    agent: context.agent,
                    source: { type: "tool", messageID: context.messageID, id: context.id },
                  })
                  .pipe(Effect.mapError((err) => new ToolFailure({ message: "Workflow start denied", error: err })))
                const run = yield* workflows.start({
                  sessionID: context.sessionID,
                  workflow: input.name,
                  ...(input.input ? { input: input.input } : {}),
                })
                return {
                  output: { count: 1, run: run.id, status: run.status },
                  content: `Workflow ${run.workflow} started (run ${run.id}). It runs in the background and messages you its result; do not duplicate its work.`,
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
