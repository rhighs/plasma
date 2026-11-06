export * as SubagentTool from "./subagent.js"

import { ToolFailure } from "@plasma/ai"
import type { Context } from "@plasma/plugin/effect/plugin"
import type { SessionHooks } from "@plasma/plugin/effect/session"
import { DateTime, Effect, Predicate, Schema } from "effect"
import { Agent } from "../../agent.js"
import { Permission } from "../../permission.js"
import { Session } from "../../session.js"
import { SessionSchema } from "../../session/schema.js"
import { SubagentJob } from "../../session/subagent-job.js"
import { TaskRunner } from "../../task/runner.js"

export const name = "subagent"

const backgroundResult = (sessionID: SessionSchema.ID, taskID: string) => ({
  sessionID,
  taskID,
  status: "running" as const,
  output: [
    `The subagent is working in the background (sessionID: ${sessionID}). You will be notified automatically when it finishes.`,
    "DO NOT sleep, poll for progress, ask the subagent for status, or duplicate this subagent's work; avoid working with the same files or topics it is using.",
    "Work on non-overlapping tasks, or briefly tell the user what you launched and end your response.",
  ].join("\n"),
})

export const Input = Schema.Struct({
  agent: Schema.String.annotate({
    description:
      "The type of specialized agent to use for this task. If the user asks for a subagent by a name that is not one of the available subagents, they most likely mean a model: pick a suitable agent and pass the name through the model parameter instead.",
  }),
  description: Schema.String.annotate({ description: "A short 3-5 word label for the task, displayed to the user" }),
  prompt: Schema.String.annotate({ description: "The task for the subagent to perform" }),
  model: Schema.optionalKey(Schema.String).annotate({
    description:
      'Omit to use the agent\'s model. Pass a model tier listed in this tool\'s description when the task clearly needs a faster or stronger model. Pass "providerID/modelID", or "providerID/modelID#variant" to include a variant, ONLY when the user explicitly asks for a particular model or variant. Do not guess the ID: look the model up with the models tool, filtering to your own provider first.',
  }),
  sessionID: Schema.optionalKey(SessionSchema.ID).annotate({
    description:
      "Continue a specific previous subagent conversation by passing its sessionID. Calls without a sessionID start a new conversation.",
  }),
  background: Schema.optionalKey(Schema.Boolean).annotate({
    description:
      "Defaults to true: the subagent runs in the background and this call returns immediately. You will be notified when it completes. DO NOT sleep, poll, or proactively check on its progress. Pass false only when you cannot continue without its result.",
  }),
})

export const Output = Schema.Struct({
  sessionID: SessionSchema.ID,
  taskID: Schema.String,
  status: Schema.Literals(["completed", "running"]),
  output: Schema.String,
})
export const cancelName = "subagent_cancel"
export const resumeName = "session_resume"

export const ResumeInput = Schema.Struct({
  sessionID: SessionSchema.ID.annotate({ description: "The ID of an interrupted or failed child of this session." }),
})

export const CancelInput = Schema.Struct({
  sessionID: SessionSchema.ID.annotate({ description: "The sessionID of a subagent this session started." }),
})

export const CancelOutput = Schema.Struct({
  sessionID: SessionSchema.ID,
  state: SubagentJob.State,
})

export const cancelDescription = [
  "Cancels a subagent this session started, typically one running in the background, when its work is no longer needed.",
  "The subagent is interrupted and its task ends as cancelled. Its session keeps the partial work; use session_resume with its sessionID to resume it, or pass its sessionID to the subagent tool with new instructions.",
].join("\n")

export const description = [
  "Spawns an agent in a child session to work on the specified task.",
  "The output includes a sessionID you can pass back later to continue that specific conversation with the subagent.",
  "New child sessions start with fresh context, so include all relevant context and instructions when you don't pass a sessionID.",
  "Background (default) launches it asynchronously and returns immediately; you are notified when it finishes, so keep working or end your turn meanwhile.",
  "Foreground (background=false) runs the subagent to completion and returns its final response; use it only when your next step needs that result.",
].join("\n")

export const Plugin = {
  id: "plasma.tool.subagent",
  effect: Effect.fn("SubagentTool.Plugin")(function* (ctx: Context) {
    const sessions = yield* Session.Service
    const agents = yield* Agent.Service
    const runner = yield* TaskRunner.Service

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
              const background = input.background !== false
              const launched = yield* runner.launch({
                parentID: context.sessionID,
                title: input.description,
                prompt: input.prompt,
                agent: input.agent,
                ...(input.model === undefined ? {} : { model: input.model }),
                ...(input.sessionID === undefined ? {} : { sessionID: input.sessionID }),
                background,
                source: { agent: context.agent, messageID: context.messageID, id: context.id },
              })
              yield* context.progress({ sessionID: launched.sessionID, status: "running" })
              const result = background
                ? yield* runner.background(launched)
                : yield* runner.block(launched, context.sessionID)
              if (result.status === "running") return backgroundResult(result.sessionID, result.task.id)
              // Failure surfaces keep the sessionID visible so the model can continue the child.
              if (result.status === "failed")
                return yield* new ToolFailure({
                  message: `Subagent failed (sessionID: ${result.sessionID}, taskID: ${result.task.id}): ${result.output || "unknown error"}`,
                })
              if (result.status === "cancelled")
                return yield* new ToolFailure({ message: `Subagent cancelled (sessionID: ${result.sessionID})` })
              if (result.status === "timed_out")
                return yield* new ToolFailure({
                  message: `Subagent timed out (sessionID: ${result.sessionID}): ${result.output}. The subagent was interrupted; pass its sessionID to continue it.`,
                })
              return {
                sessionID: result.sessionID,
                taskID: result.task.id,
                status: "completed" as const,
                output: result.output,
              }
            }).pipe(
              Effect.map((output) => ({
                output,
                content:
                  output.status === "completed"
                    ? `<subagent sessionID="${output.sessionID}" taskID="${output.taskID}" state="completed">\n${output.output}\n</subagent>`
                    : output.output,
                metadata: { sessionID: output.sessionID, taskID: output.taskID, status: output.status },
              })),
            ),
        }),
      )
      .pipe(Effect.orDie)

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name: cancelName,
          options: { codemode: false, permission: name },
          description: cancelDescription,
          input: CancelInput,
          output: CancelOutput,
          execute: (input, context) =>
            Effect.gen(function* () {
              const child = yield* sessions
                .get(input.sessionID)
                .pipe(
                  Effect.mapError(
                    (error) => new ToolFailure({ message: `Subagent session not found: ${input.sessionID}`, error }),
                  ),
                )
              if (child.parentID !== context.sessionID)
                return yield* new ToolFailure({ message: `Session ${child.id} is not a child of the current session` })
              return { sessionID: child.id, state: yield* runner.cancel(child.id) }
            }).pipe(
              Effect.map((output) => ({
                output,
                content: `Subagent ${output.sessionID} is ${output.state}.`,
                metadata: output,
              })),
            ),
        }),
      )
      .pipe(Effect.orDie)

    yield* ctx.tool
      .transform((editor) =>
        editor.add({
          name: resumeName,
          options: { codemode: false, permission: name },
          description:
            "Explicitly resume an interrupted or failed child session by ID, keeping its transcript, agent and model. Runs in the background and opens an inspection tab in the requesting TUI. Only children of this session are eligible; running, archived and completed sessions cannot be resumed. You will be notified when it finishes.",
          input: ResumeInput,
          output: Output,
          execute: (input, context) =>
            Effect.gen(function* () {
              const child = yield* sessions
                .get(input.sessionID)
                .pipe(
                  Effect.mapError(
                    (error) => new ToolFailure({ message: `Subagent session not found: ${input.sessionID}`, error }),
                  ),
                )
              if (child.parentID !== context.sessionID)
                return yield* new ToolFailure({ message: `Session ${child.id} is not a child of the current session` })
              if (child.time.archived !== undefined)
                return yield* new ToolFailure({ message: `Session ${child.id} is archived` })
              if ((yield* sessions.active).has(child.id))
                return yield* new ToolFailure({ message: `Session ${child.id} is active` })
              if (child.outcome === "succeeded")
                return yield* new ToolFailure({ message: `Session ${child.id} already succeeded` })
              if (child.agent === undefined)
                return yield* new ToolFailure({ message: `Session ${child.id} has no agent` })
              if (child.outcome !== "interrupted" && child.outcome !== "failed")
                return yield* new ToolFailure({ message: `Session ${child.id} has no resumable outcome` })
              const launched = yield* runner.launch({
                parentID: context.sessionID,
                sessionID: child.id,
                title: child.title ?? "Resumed subagent",
                agent: child.agent,
                anyAgent: true,
                onlyIfIdle: {
                  outcome: child.outcome,
                  idle: child.time.idle && DateTime.toEpochMillis(child.time.idle),
                  agent: child.agent,
                  model: child.model,
                },
                prompt:
                  "Your parent session explicitly resumed your work. Continue from where you left off without repeating completed work.",
                background: true,
                source: { agent: context.agent, messageID: context.messageID, id: context.id },
              })
              const result = yield* runner.background(launched)
              const output = backgroundResult(result.sessionID, result.task.id)
              return {
                output,
                content: output.output,
                metadata: {
                  "plasma.session_resume": {
                    sessionID: child.id,
                    requesterID: context.sessionID,
                    taskID: result.task.id,
                  },
                },
              }
            }),
        }),
      )
      .pipe(Effect.orDie)

    yield* ctx.tool.hook("execute.before", (event) =>
      Effect.sync(() => {
        if (event.tool !== name || !Predicate.isObject(event.input)) return
        if (event.input.model !== "" && event.input.sessionID !== "") return
        const input = { ...event.input }
        if (input.model === "") delete input.model
        if (input.sessionID === "") delete input.sessionID
        event.input = input
      }),
    )

    const hook = (event: SessionHooks["context"]) =>
      Effect.gen(function* () {
        const tool = event.tools[name]
        if (!tool) return
        const selected = yield* agents.resolve(event.agent)
        if (!selected) return
        const available = (yield* agents.list())
          .filter(
            (agent) =>
              agent.mode !== "primary" &&
              !agent.hidden &&
              Permission.evaluate(name, agent.id, selected.permissions).effect !== "deny",
          )
          .toSorted((a, b) => a.id.localeCompare(b.id))
        if (available.length === 0) return
        const configured = yield* runner.tiers
        tool.description = [
          tool.description,
          "",
          "Available subagents:",
          ...available.map(
            (agent) =>
              `- ${agent.id}: ${agent.description ?? "This subagent should only be called when explicitly requested."}`,
          ),
          ...(configured.length === 0
            ? []
            : [
                "",
                "Model tiers (pass the tier name as model):",
                ...configured.map(
                  (item) =>
                    `- ${item.tier}: ${item.selection.providerID}/${item.selection.model}${item.selection.variant === undefined ? "" : `#${item.selection.variant}`}`,
                ),
              ]),
        ].join("\n")
      })
    yield* ctx.session.hook("context", hook)
    yield* ctx.session.hook("compaction", hook)
    yield* ctx.session.hook("generate", hook)
  }),
}
