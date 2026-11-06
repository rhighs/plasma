export * as WorkflowTool from "./workflow.js"

import { existsSync } from "node:fs"
import path from "node:path"
import { ToolFailure } from "@plasma/ai"
import type { Context } from "@plasma/plugin/effect/plugin"
import { Effect, Schema } from "effect"
import { Permission } from "../../permission.js"
import { Session } from "../../session.js"
import type { SessionSchema } from "../../session/schema.js"
import { Workflow } from "../../workflow.js"

export const name = "workflow"

export const Input = Schema.Struct({
  script: Schema.optionalKey(Schema.String.check(Schema.isMaxLength(524288))).annotate({
    description:
      "Self-contained workflow script. Must begin with `export const meta = { name, description, phases }` (a pure literal), followed by a plain-JavaScript body that uses agent()/parallel()/pipeline()/phase()/log().",
  }),
  name: Schema.optionalKey(Schema.String).annotate({
    description: "Name of a saved or built-in workflow to run (see <available_workflows>).",
  }),
  scriptPath: Schema.optionalKey(Schema.String).annotate({
    description:
      "Path to a workflow script file, such as the one a previous launch returned. Takes precedence over script and name; edit the file and pass it again to iterate without resending the script.",
  }),
  args: Schema.optionalKey(Schema.Unknown).annotate({
    description:
      "Any JSON value; the script sees it verbatim as the global `args`. Pass arrays and objects as JSON values, not as a JSON-encoded string.",
  }),
  resumeFromRunId: Schema.optionalKey(Schema.String).annotate({
    description:
      "Run ID of an earlier run of this session to resume: agents whose (prompt, opts) are unchanged return their journaled results instantly; the first changed or new agent and everything after it run live.",
  }),
  description: Schema.optionalKey(Schema.String).annotate({ description: "Ignored — set the description in meta." }),
  title: Schema.optionalKey(Schema.String).annotate({ description: "Ignored — set the name in meta." }),
})

const Output = Schema.Struct({
  count: Schema.Number,
  run: Schema.optionalKey(Schema.String),
  status: Schema.optionalKey(Schema.String),
  scriptPath: Schema.optionalKey(Schema.String),
})

export const description = `Execute a workflow script that orchestrates multiple subagents deterministically. Workflows run in the background: this tool returns immediately with a run ID, and a <task-notification> message arrives when the run ends. The user watches live progress with /workflows.

Use it when the user asks for a workflow or multi-agent orchestration, says "ultracode", or a task needs many independent agents. Pass the script inline via \`script\`, a saved workflow via \`name\`, or a file via \`scriptPath\`.

Every script must begin with \`export const meta = {...}\`: a PURE LITERAL (no variables, calls, spreads or template interpolation) giving the workflow's \`name\`, a one-line \`description\`, and optionally \`whenToUse\` and \`phases\` — one \`{ title, detail? }\` per phase() call, titles matched exactly.
  export const meta = {
    name: 'find-flaky-tests',
    description: 'Find flaky tests and propose fixes',
    phases: [{ title: 'Scan', detail: 'grep test logs for retries' }, { title: 'Fix' }],
  }
  phase('Scan')
  const flaky = await agent('grep CI logs for retry markers', { schema: FLAKY_SCHEMA })

Script body globals:
- agent(prompt, opts?): Promise<any> — spawn a subagent. Without schema it returns the agent's final text; with schema (a JSON Schema with {type: 'object', properties} at the root) it returns the validated object. Returns null if the user skips the agent or it fails terminally (filter with .filter(Boolean)). opts.label sets the display label (default: the first 60 characters of the prompt). opts.phase assigns the progress group (use it inside pipeline()/parallel() stages). opts.model overrides the model: opus, sonnet, haiku, fable, a tier (fast, standard, strong) or providerID/modelID — omit it to inherit the session model. opts.effort picks a reasoning variant ('low' | 'medium' | 'high' | 'xhigh' | 'max') when the model has one. opts.isolation: 'worktree' runs the agent in a fresh git worktree — expensive, use it only when agents edit files in parallel. opts.agentType runs a named agent instead of the default one.
- pipeline(items, stage1, stage2, ...): Promise<any[]> — runs each item through all stages with NO barrier between stages. Every stage receives (prevResult, originalItem, index). A stage that throws or returns null drops that item to null and skips its remaining stages. This is the default for multi-stage work.
- parallel(thunks): Promise<any[]> — runs functions concurrently and waits for all of them (a barrier). A thunk that throws resolves to null; the call never rejects. Pass functions, not promises: parallel(items.map(x => () => agent(...))).
- phase(title): starts a progress group; later agent() calls are grouped under it. log(message): a narrator line in the progress view. console.log/warn/error also log.
- args: the tool's args value, verbatim. budget: {total, spent(), remaining()} — total is null unless a token budget was set, and remaining() is then Infinity.
- workflow(nameOrRef, args?): runs a saved workflow ({scriptPath} for a file) inline and returns its result; its agents appear under a "▸ name" group. Nesting is one level only.

Rules:
- Scripts are plain JavaScript, not TypeScript. Top-level await and top-level return work; the returned value (JSON-serialisable) is the workflow result.
- Date.now(), Math.random() and an argument-less new Date() throw: they would break resume. Pass timestamps via args; vary prompts or labels by index instead of random numbers.
- No filesystem, network or Node.js APIs in the script itself: agents do the work.
- Concurrent agents are capped at min(16, CPUs - 2) per run (config workflow.max_parallel); excess calls queue. A run may start at most 1000 agents (workflow.max_tasks), and one parallel()/pipeline() call takes at most 4096 items.
- Subagents' final text IS the return value, so they return raw data. Ask for structure with schema rather than parsing prose.
- Default to pipeline(); use a barrier only when a stage needs all prior results together (dedup across findings, an early exit on zero results, comparing against the other findings).
- Quality patterns: adversarial verify (several independent skeptics per finding, kill it if most refute), perspective-diverse verify (one lens each: correctness, security, does it reproduce), judge panel (several independent attempts scored by judges), loop-until-dry (keep finding until K rounds add nothing new), a final completeness critic. If the script bounds coverage, log() what it dropped.

Resume: the result names the script file and run ID. To resume after a pause, a failure or an edit, call workflow({scriptPath, resumeFromRunId}) — the longest unchanged prefix of agent() calls returns cached results; the first edited or new call and everything after it runs live.`

const RUN_ID = /^wfr_[A-Za-z0-9-]+$/

export const Plugin = {
  id: "plasma.tool.workflow",
  effect: Effect.fn("WorkflowTool.Plugin")(function* (ctx: Context) {
    const sessions = yield* Session.Service
    const workflows = yield* Workflow.Service
    const permission = yield* Permission.Service

    const root = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
      let cur = yield* sessions.get(sessionID)
      while (cur.parentID) cur = yield* sessions.get(cur.parentID)
      return cur
    })

    const resume = Effect.fnUntraced(function* (owner: SessionSchema.ID, id: string, input: typeof Input.Type) {
      if (!RUN_ID.test(id) || !Schema.is(Workflow.RunID)(id))
        return yield* new ToolFailure({ message: `Not a run ID: ${id}` })
      const detail = yield* workflows.get(id)
      if (detail.run.sessionID !== owner)
        return yield* new ToolFailure({ message: `Run ${id} belongs to another session.` })
      return yield* workflows.relaunch({
        runID: id,
        ...(input.scriptPath ? { path: input.scriptPath } : {}),
        ...(input.args !== undefined ? { args: input.args } : {}),
      })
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
              if (!input.script && !input.name && !input.scriptPath && !input.resumeFromRunId)
                return yield* new ToolFailure({ message: "Must provide script, name, scriptPath, or runId" })
              const owner = yield* root(context.sessionID)
              if (owner.id !== context.sessionID)
                return yield* new ToolFailure({ message: "Only a top-level session can start a workflow." })
              const scriptPath = input.scriptPath ? path.resolve(owner.location.directory, input.scriptPath) : undefined
              if (scriptPath && !existsSync(scriptPath))
                return yield* new ToolFailure({ message: `Workflow script not found: ${scriptPath}` })
              if (input.name && !scriptPath && !input.resumeFromRunId) {
                const defs = yield* workflows.definitions(context.sessionID)
                if (!defs.some((def) => def.name === input.name))
                  return yield* new ToolFailure({
                    message: `Workflow "${input.name}" not found. Available: ${defs.map((def) => def.name).join(", ") || "(none)"}`,
                  })
              }
              yield* permission
                .assert({
                  action: name,
                  resources: [scriptPath || input.script || !input.name ? "dynamic" : input.name],
                  sessionID: context.sessionID,
                  agent: context.agent,
                  source: { type: "tool", messageID: context.messageID, id: context.id },
                })
                .pipe(Effect.mapError((err) => new ToolFailure({ message: "Workflow start denied", error: err })))
              const run = input.resumeFromRunId
                ? yield* resume(owner.id, input.resumeFromRunId, { ...input, ...(scriptPath ? { scriptPath } : {}) })
                : yield* workflows.start({
                    sessionID: context.sessionID,
                    workflow: input.name ?? "dynamic",
                    ...(scriptPath
                      ? { path: scriptPath }
                      : !input.name && input.script
                        ? { script: input.script }
                        : {}),
                    ...(input.args !== undefined
                      ? {
                          args: input.args,
                          input: typeof input.args === "string" ? input.args : JSON.stringify(input.args),
                        }
                      : {}),
                  })
              return {
                output: { count: 1, run: run.id, status: run.status, ...(run.path ? { scriptPath: run.path } : {}) },
                content: [
                  `Workflow launched in background. Run ID: ${run.id}`,
                  ...(run.description ? [`Summary: ${run.description}`] : []),
                  ...(run.path
                    ? [
                        `Script file: ${run.path}`,
                        `(Edit this file and re-invoke workflow with {scriptPath: "${run.path}"} to iterate without resending the script.)`,
                        `To resume after editing the script: workflow({scriptPath: "${run.path}", resumeFromRunId: "${run.id}"}) — completed agents return cached results (cached results may themselves be empty).`,
                      ]
                    : []),
                  "",
                  "You will be notified when it completes. Use /workflows to watch live progress.",
                ].join("\n"),
              }
            }).pipe(Effect.mapError(failure)),
        })
      })
      .pipe(Effect.orDie)
  }),
}
