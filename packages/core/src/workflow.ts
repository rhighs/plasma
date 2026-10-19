export * as Workflow from "./workflow.js"

import { AsyncLocalStorage } from "node:async_hooks"
import { existsSync, mkdirSync, writeFileSync } from "node:fs"
import path from "node:path"
import { fromMetadata } from "@supercode/schema/session-goal"
import { Workflow } from "@supercode/schema/workflow"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { Hash } from "@supercode/util/hash"
import { AppProcess } from "@supercode/util/process"
import { and, asc, desc, eq, inArray } from "drizzle-orm"
import { Context, Duration, Effect, Fiber, Layer, Schema } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Bus } from "./bus.js"
import { Config } from "./config.js"
import { Database } from "./database/database.js"
import { Form } from "./form.js"
import { LifecycleHooks } from "./lifecycle-hooks.js"
import { LocationServiceMap } from "./location-service-map.js"
import { Mailbox } from "./mailbox.js"
import { Permission } from "./permission.js"
import { Session } from "./session.js"
import type { SessionSchema } from "./session/schema.js"
import { Task } from "./task.js"
import { TaskRunner } from "./task/runner.js"
// ast-grep-ignore: no-star-import
import type * as Api from "./workflow/api.js"
import { WorkflowDesign } from "./workflow/design.js"
import { WorkflowLoader } from "./workflow/loader.js"
import { WorkflowRunTable, WorkflowStepTable } from "./workflow/sql.js"
import { WorkflowStore } from "./workflow/store.js"

export const RunID = Workflow.RunID
export type RunID = Workflow.RunID
export type Run = Workflow.Run
export type Step = Workflow.Step
export type Detail = Workflow.Detail
export type Definition = Workflow.Definition
export const Event = Workflow.Event
export type { Api }

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("Workflow.NotFoundError", {
  id: Schema.String,
}) {}

export class StartError extends Schema.TaggedError<StartError>()("Workflow.StartError", {
  message: Schema.String,
}) {}

export class StateError extends Schema.TaggedError<StateError>()("Workflow.StateError", {
  message: Schema.String,
}) {}

export const DEFAULT_MAX_PARALLEL = 3
export const DEFAULT_MAX_TASKS = 40
const SHELL_TIMEOUT = 10 * 60 * 1000
const OUTPUT_TAIL = 4000
const STOP_WAIT = Duration.seconds(10)
const SCHEMA_RETRIES = 2

/** Thrown into a script when its run is paused or cancelled; scripts should let it propagate. */
export class Stopped extends Error {
  override readonly name = "WorkflowStopped"
}

/** A step that failed. Uncaught, it fails the run; retrying the run starts again at this step. */
export class StepFailed extends Error {
  override readonly name = "WorkflowStepFailed"
  constructor(
    readonly step: string,
    message: string,
  ) {
    super(message)
  }
}

export interface StartInput {
  readonly sessionID: SessionSchema.ID
  readonly workflow: string
  readonly input?: string
  /** Module source for a dynamic workflow; written to a run-scoped file before the run starts. */
  readonly script?: string
  /** An existing script file to run as a dynamic workflow. */
  readonly path?: string
}

export interface SaveInput {
  readonly runID: RunID
  /** Defaults to the run's workflow name. */
  readonly name?: string
  readonly scope: "project" | "global"
}

export interface SaveDesignInput {
  readonly sessionID: SessionSchema.ID
  readonly design: Workflow.Design
  readonly scope: "project" | "global"
  /** The revision the editor started from; a mismatch means another client saved first. */
  readonly expectedRevision?: number
}

export interface ListInput {
  readonly sessionID?: SessionSchema.ID
  readonly active?: boolean
  readonly limit?: number
}

export interface Interface {
  readonly definitions: (sessionID: SessionSchema.ID) => Effect.Effect<Definition[], Session.NotFoundError>
  readonly start: (input: StartInput) => Effect.Effect<Run, Session.NotFoundError | StartError>
  readonly get: (id: RunID) => Effect.Effect<Detail, NotFoundError>
  readonly list: (input: ListInput) => Effect.Effect<Run[]>
  /** Stops a running run so it can resume later; in-flight steps become interrupted. */
  readonly pause: (id: RunID, reason?: string) => Effect.Effect<Run, NotFoundError>
  /** Continues a paused or waiting run, replaying finished steps. */
  readonly resume: (id: RunID) => Effect.Effect<Run, NotFoundError | StateError | StartError>
  /** Runs a failed run again from its first unfinished step. */
  readonly retry: (id: RunID) => Effect.Effect<Run, NotFoundError | StateError | StartError>
  readonly cancel: (id: RunID) => Effect.Effect<Run, NotFoundError>
  /** Pauses every running run a Session owns, as when the user presses Esc. */
  readonly interrupt: (sessionID: SessionSchema.ID) => Effect.Effect<Run[]>
  /** Continues the runs a server restart paused, so a workflow survives a refresh. */
  readonly resumeRestarted: Effect.Effect<void>
  /** Copies a run's script into the project or global workflows directory so it can be run by name. */
  readonly save: (input: SaveInput) => Effect.Effect<Definition, NotFoundError | StartError>
  readonly designs: (sessionID: SessionSchema.ID) => Effect.Effect<Workflow.Design[], Session.NotFoundError>
  /** Validates and writes a design as `<name>.design.json`, bumping its revision; runs it by name like any workflow. */
  readonly saveDesign: (
    input: SaveDesignInput,
  ) => Effect.Effect<Workflow.Design, Session.NotFoundError | StartError | StateError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Workflow") {}

interface Active {
  readonly controller: AbortController
  stop?: "paused" | "cancelled"
  fiber?: Fiber.Fiber<void>
}

const scope = new AsyncLocalStorage<{ readonly prefix: string }>()

export function parseJson(text: string): unknown {
  const attempts = [
    text.trim(),
    /```(?:json)?\s*\n([\s\S]*?)```/.exec(text)?.[1]?.trim(),
    (() => {
      const start = text.search(/[[{]/)
      const end = Math.max(text.lastIndexOf("}"), text.lastIndexOf("]"))
      return start >= 0 && end > start ? text.slice(start, end + 1) : undefined
    })(),
  ]
  for (const attempt of attempts) {
    if (!attempt) continue
    try {
      return JSON.parse(attempt)
    } catch {}
  }
  return undefined
}

const JSON_REPLY = "Reply with only the JSON value requested, with no prose before or after it."

const kind = (value: unknown) => (value === null ? "null" : Array.isArray(value) ? "array" : typeof value)

/**
 * Validates a value against the JSON Schema subset workflow authors use. Returns the first problem found, or
 * undefined. Unknown keywords are ignored; this validates enough for structured agent output, not every draft.
 */
export function validateJson(schema: unknown, value: unknown, at = "value"): string | undefined {
  if (!schema || typeof schema !== "object" || Array.isArray(schema)) return undefined
  const rules = schema as Record<string, unknown>
  if (typeof rules.type === "string") {
    const actual = kind(value)
    const ok =
      rules.type === "integer"
        ? Number.isInteger(value)
        : rules.type === "number"
          ? actual === "number"
          : actual === rules.type
    if (!ok) return `${at} must be a ${rules.type}`
  }
  if (Array.isArray(rules.enum) && !rules.enum.some((item) => JSON.stringify(item) === JSON.stringify(value)))
    return `${at} must be one of ${JSON.stringify(rules.enum)}`
  if ("const" in rules && JSON.stringify(rules.const) !== JSON.stringify(value))
    return `${at} must be ${JSON.stringify(rules.const)}`
  if (typeof value === "string") {
    if (typeof rules.minLength === "number" && value.length < rules.minLength)
      return `${at} must be at least ${rules.minLength} characters`
    if (typeof rules.maxLength === "number" && value.length > rules.maxLength)
      return `${at} must be at most ${rules.maxLength} characters`
    if (typeof rules.pattern === "string" && !new RegExp(rules.pattern).test(value))
      return `${at} must match ${rules.pattern}`
  }
  if (typeof value === "number") {
    if (typeof rules.minimum === "number" && value < rules.minimum) return `${at} must be >= ${rules.minimum}`
    if (typeof rules.maximum === "number" && value > rules.maximum) return `${at} must be <= ${rules.maximum}`
  }
  if (Array.isArray(value) && rules.items) {
    for (const [index, item] of value.entries()) {
      const problem = validateJson(rules.items, item, `${at}[${index}]`)
      if (problem) return problem
    }
  }
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    const object = value as Record<string, unknown>
    if (Array.isArray(rules.required))
      for (const key of rules.required)
        if (typeof key === "string" && !(key in object)) return `${at}.${key} is required`
    const properties = rules.properties && typeof rules.properties === "object" ? rules.properties : {}
    for (const [key, sub] of Object.entries(properties)) {
      if (!(key in object)) continue
      const problem = validateJson(sub, object[key], `${at}.${key}`)
      if (problem) return problem
    }
  }
  if (Array.isArray(rules.anyOf) && !rules.anyOf.some((option) => validateJson(option, value, at) === undefined))
    return `${at} must match one of the allowed shapes`
  if (
    Array.isArray(rules.oneOf) &&
    rules.oneOf.filter((option) => validateJson(option, value, at) === undefined).length !== 1
  )
    return `${at} must match exactly one allowed shape`
  return undefined
}

/** What a task with a schema asks the model to produce. */
const schemaPrompt = (schema: Api.JsonSchema) =>
  `Reply with only a JSON value matching this JSON Schema:\n${JSON.stringify(schema)}`

/** A correction turn for a reply that did not match the schema. */
const correctionPrompt = (schema: Api.JsonSchema, problem: string, parsed: unknown) =>
  [
    "Your previous reply did not match the required JSON Schema.",
    `Problem: ${problem}`,
    `Schema: ${JSON.stringify(schema)}`,
    ...(parsed === undefined
      ? ["Your reply was not JSON."]
      : [`Your reply was: ${JSON.stringify(parsed).slice(0, 2000)}`]),
    "Reply with only a corrected JSON value.",
  ].join("\n")

const message = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause))

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    const bus = yield* Bus.Service
    const sessions = yield* Session.Service
    const locations = yield* LocationServiceMap.Service
    const mailbox = yield* Mailbox.Service
    const tasks = yield* Task.Service
    const hooks = yield* LifecycleHooks.Service
    const processes = yield* AppProcess.Service
    const global = yield* Global.Service
    const services = yield* Effect.context<never>()
    const active = new Map<RunID, Active>()
    const runScope = yield* Effect.scope

    const readRun = Effect.fnUntraced(function* (id: RunID) {
      const row = yield* WorkflowStore.byID(db, id)
      if (!row) return yield* new NotFoundError({ id })
      return WorkflowStore.run(row)
    })

    const updateRun = Effect.fnUntraced(function* (id: RunID, values: Partial<typeof WorkflowRunTable.$inferInsert>) {
      yield* db
        .update(WorkflowRunTable)
        .set({ ...values, time_updated: Date.now() })
        .where(eq(WorkflowRunTable.id, id))
        .run()
        .pipe(Effect.orDie)
      const run = yield* readRun(id).pipe(Effect.orDie)
      yield* bus.publish(Workflow.Event.RunUpdated, { run })
      return run
    })

    const readStep = (runID: RunID, id: string) =>
      db
        .select()
        .from(WorkflowStepTable)
        .where(and(eq(WorkflowStepTable.run_id, runID), eq(WorkflowStepTable.id, id)))
        .get()
        .pipe(Effect.orDie)

    const writeStep = Effect.fnUntraced(function* (
      runID: RunID,
      id: string,
      values: Partial<typeof WorkflowStepTable.$inferInsert>,
    ) {
      const now = Date.now()
      const existing = yield* readStep(runID, id)
      if (existing)
        yield* db
          .update(WorkflowStepTable)
          .set({ ...values, time_updated: now })
          .where(and(eq(WorkflowStepTable.run_id, runID), eq(WorkflowStepTable.id, id)))
          .run()
          .pipe(Effect.orDie)
      else
        yield* db
          .insert(WorkflowStepTable)
          .values({
            run_id: runID,
            id,
            kind: values.kind ?? "step",
            title: values.title ?? id,
            state: values.state ?? "pending",
            attempt: values.attempt ?? 1,
            fingerprint: values.fingerprint ?? "",
            ...values,
            time_created: now,
            time_updated: now,
          })
          .run()
          .pipe(Effect.orDie)
      const row = yield* readStep(runID, id)
      if (row) yield* bus.publish(Workflow.Event.StepUpdated, { step: WorkflowStore.step(row) })
      return row
    })

    const roots = (session: SessionSchema.Info) => WorkflowLoader.roots(session, global.config)

    const definitions: Interface["definitions"] = Effect.fn("Workflow.definitions")(function* (sessionID) {
      const session = yield* sessions.get(sessionID)
      return yield* Effect.forEach(WorkflowLoader.list(roots(session)), (def) =>
        !def.path || (def.description && def.phases)
          ? Effect.succeed(def)
          : Effect.tryPromise(() => WorkflowLoader.load(def)).pipe(
              Effect.map((loaded) => ({
                ...def,
                ...(loaded.description ? { description: loaded.description } : {}),
                ...(loaded.phases ? { phases: loaded.phases } : {}),
              })),
              Effect.orElseSucceed(() => def),
            ),
      )
    })

    const settings = Effect.fnUntraced(function* (session: SessionSchema.Info) {
      const entries = yield* Config.Service.use((config) => config.entries()).pipe(
        Effect.provide(locations.get(session.location)),
        Effect.orDie,
      )
      const cfg = Config.latest(entries, "workflow")
      return {
        verify: cfg?.verify ?? [],
        maxParallel: Math.max(1, cfg?.max_parallel ?? DEFAULT_MAX_PARALLEL),
        maxTasks: Math.max(1, cfg?.max_tasks ?? DEFAULT_MAX_TASKS),
        autoComplete: Config.latest(entries, "goal")?.auto_complete === true,
      }
    })

    const stopping = (runID: RunID) => active.get(runID)?.stop

    const drive = Effect.fnUntraced(function* (runID: RunID, definition: Api.Loaded) {
      const run = yield* readRun(runID).pipe(Effect.orDie)
      const session = yield* sessions.get(run.sessionID).pipe(Effect.orDie)
      const cfg = yield* settings(session)
      const entry = active.get(runID)
      if (!entry) return
      const signal = entry.controller.signal
      const location = locations.get(session.location)
      const run$ = <A, E>(effect: Effect.Effect<A, E, never>) =>
        Effect.runPromiseWith(services)(effect, { signal }).catch((cause: unknown) => {
          if (signal.aborted) throw new Stopped("The workflow was stopped")
          throw cause
        })
      const inLocation = <A, E, R>(effect: Effect.Effect<A, E, R>) =>
        effect.pipe(Effect.provide(location)) as Effect.Effect<A, E, never>

      const counters = new Map<string, number>()
      const prefix = () => scope.getStore()?.prefix ?? ""
      const key = (kind: string, id?: string) => {
        if (id) return id
        const at = prefix()
        const next = (counters.get(at) ?? 0) + 1
        counters.set(at, next)
        return `${at}${kind}#${next}`
      }
      let tasksStarted = 0
      let writing = 0
      // Phases declared in `meta` were pre-created as pending steps; a matching ctx.phase() consumes its step
      // instead of appending a new one, so the UI shows one row per declared phase.
      const declared = new Map<string, string[]>()
      for (const [index, item] of (definition.phases ?? []).entries()) {
        const ids = declared.get(item.title) ?? []
        ids.push(`phase#${index + 1}`)
        declared.set(item.title, ids)
      }

      const guard = () => {
        if (signal.aborted) throw new Stopped("The workflow was stopped")
      }

      // Every context operation is a persisted step. A completed step with the same input replays its result.
      const step = async <A>(input: {
        readonly id: string
        readonly kind: Workflow.StepKind
        readonly title: string
        readonly input?: unknown
        readonly exec: (previous: typeof WorkflowStepTable.$inferSelect | undefined) => Effect.Effect<A, unknown, never>
        /** A failure reason for a result that should not replay on resume, though the step still returns it. */
        readonly failed?: (result: A) => string | undefined
      }): Promise<A> => {
        guard()
        const fingerprint = Hash.fast(JSON.stringify([input.kind, input.input ?? null]))
        const previous = await run$(readStep(runID, input.id))
        if (previous?.state === "completed" && previous.fingerprint === fingerprint) return previous.result as A
        const started = Date.now()
        await run$(
          Effect.all([
            writeStep(runID, input.id, {
              kind: input.kind,
              title: input.title,
              state: "running",
              attempt: previous ? previous.attempt + 1 : 1,
              fingerprint,
              input: input.input ?? null,
              result: null,
              error: null,
              parent_id: prefix().replace(/\/$/, "") || null,
              time_started: started,
              time_completed: null,
            }),
            updateRun(runID, { current_step: input.id }),
          ]),
        )
        const outcome = await run$(
          input.exec(previous).pipe(
            Effect.map((value) => ({ ok: true as const, value })),
            Effect.catch((cause) => Effect.succeed({ ok: false as const, cause })),
            Effect.onInterrupt(() =>
              writeStep(runID, input.id, {
                state: stopping(runID) === "cancelled" ? "cancelled" : "interrupted",
                time_completed: Date.now(),
              }),
            ),
          ),
        )
        if (!outcome.ok) {
          if (outcome.cause instanceof Stopped) throw outcome.cause
          const error = message(outcome.cause)
          await run$(writeStep(runID, input.id, { state: "failed", error, time_completed: Date.now() }))
          throw new StepFailed(input.id, error)
        }
        const reason = input.failed?.(outcome.value)
        await run$(
          writeStep(runID, input.id, {
            state: reason ? "failed" : "completed",
            result: (outcome.value ?? null) as never,
            error: reason ?? null,
            time_completed: Date.now(),
          }),
        )
        return outcome.value
      }

      const shell = (command: string, timeout = SHELL_TIMEOUT, cwd = session.location.directory) =>
        processes
          .run(ChildProcess.make("bash", ["-c", command], { cwd, stdin: "ignore", extendEnv: true }), {
            combineOutput: true,
            maxOutputBytes: 1024 * 1024,
            timeout: Duration.millis(timeout),
          })
          .pipe(
            Effect.map((result) => {
              const output = (result.output ?? Buffer.concat([result.stdout, result.stderr])).toString("utf8")
              return { ok: result.exitCode === 0, code: result.exitCode, output: output.slice(-OUTPUT_TAIL) }
            }),
            Effect.catch((error) => Effect.succeed({ ok: false, code: -1, output: message(error.cause ?? error) })),
          )

      const goal = fromMetadata(session.metadata)
      const ctx: Api.Context = {
        input: run.input ?? "",
        run: { id: run.id, sessionID: run.sessionID, workflow: run.workflow },
        ...(goal && goal.status !== "completed" ? { goal: { text: goal.text, criteria: goal.acceptance ?? [] } } : {}),
        verifyCommands: cfg.verify,

        task: (options) => {
          const id = key("task", options.id)
          const agent = options.agent ?? "general"
          const continued = typeof options.continue === "string" ? options.continue : options.continue?.sessionID
          return step<Api.TaskResult>({
            id,
            kind: "task",
            title: options.title,
            input: {
              title: options.title,
              prompt: options.prompt,
              agent,
              model: options.model ?? null,
              json: options.json ?? false,
              continue: continued ?? null,
              isolation: options.isolation ?? null,
            },
            exec: (previous) =>
              inLocation(
                Effect.gen(function* () {
                  tasksStarted++
                  if (tasksStarted > cfg.maxTasks)
                    return yield* Effect.fail(
                      new Error(`The run started more than ${cfg.maxTasks} tasks (workflow.max_tasks).`),
                    )
                  const runner = yield* TaskRunner.Service
                  const tiers = yield* runner.tiers
                  const model =
                    options.model && ["fast", "standard", "strong"].includes(options.model)
                      ? tiers.some((item) => item.tier === options.model)
                        ? options.model
                        : undefined
                      : options.model
                  const writes = yield* runner.writes(agent)
                  const isolation =
                    options.isolation ?? (writes && writing > 0 && !continued ? ("worktree" as const) : undefined)
                  const prior =
                    previous?.task_id && previous.fingerprint
                      ? yield* tasks.get(Task.ID.make(previous.task_id)).pipe(Effect.option)
                      : undefined
                  const resumable =
                    prior?._tag === "Some" && prior.value.sessionID && previous?.state !== "completed"
                      ? prior.value
                      : undefined
                  const first = resumable
                    ? [
                        previous?.state === "failed"
                          ? `Your previous attempt failed: ${previous.error ?? "unknown error"}. Continue and finish the task.`
                          : "You were interrupted. Continue the task where you stopped and finish it.",
                        ...(options.schema ? [schemaPrompt(options.schema)] : options.json ? [JSON_REPLY] : []),
                      ].join("\n")
                    : options.schema
                      ? `${options.prompt}\n\n${schemaPrompt(options.schema)}`
                      : options.json
                        ? `${options.prompt}\n\n${JSON_REPLY}`
                        : options.prompt
                  if (writes) writing++
                  return yield* Effect.gen(function* () {
                    const once = Effect.fnUntraced(function* (
                      prompt: string,
                      follow?: { readonly taskID: string; readonly sessionID: string },
                    ) {
                      const launched = yield* runner.launch({
                        parentID: run.sessionID,
                        title: options.title,
                        prompt,
                        agent,
                        ...(model ? { model } : {}),
                        ...(follow
                          ? { sessionID: follow.sessionID as SessionSchema.ID }
                          : resumable
                            ? { taskID: resumable.id, sessionID: resumable.sessionID }
                            : continued
                              ? { sessionID: continued as SessionSchema.ID }
                              : {}),
                        workflow: { runID: run.id, stepID: id },
                        ...(isolation && !follow ? { isolation } : {}),
                        ...(options.timeout ? { timeout: options.timeout } : {}),
                      })
                      yield* writeStep(runID, id, { task_id: launched.task.id })
                      const result = yield* runner.wait(launched)
                      if (result.status === "running")
                        return yield* Effect.fail(new Error("The task moved to the background unexpectedly"))
                      // The user stopped the child (Esc in its session): pause the run instead of failing it.
                      if (result.status === "cancelled" && !signal.aborted) {
                        yield* pauseRun(runID, `Task "${options.title}" was interrupted`)
                        return yield* Effect.interrupt
                      }
                      return {
                        id: result.task.id,
                        sessionID: result.sessionID,
                        status: result.status,
                        text: result.output,
                        ...(options.json && result.status === "completed" ? { data: parseJson(result.output) } : {}),
                        ...(result.status === "completed" ? {} : { error: result.output }),
                      } satisfies Api.TaskResult
                    })
                    let value = yield* once(first)
                    if (options.schema && value.status === "completed") {
                      let parsed = parseJson(value.text)
                      let problem = validateJson(options.schema, parsed)
                      for (let retry = 0; retry < SCHEMA_RETRIES && problem; retry++) {
                        value = yield* once(correctionPrompt(options.schema, problem, parsed), {
                          taskID: value.id,
                          sessionID: value.sessionID,
                        })
                        parsed = parseJson(value.text)
                        problem =
                          value.status === "completed"
                            ? validateJson(options.schema, parsed)
                            : (value.error ?? `the task ${value.status}`)
                      }
                      if (problem) {
                        if (!options.optional)
                          return yield* Effect.fail(
                            new Error(`Task "${options.title}" did not match its schema: ${problem}`),
                          )
                        return { ...value, status: "failed" as const, error: `Schema mismatch: ${problem}` }
                      }
                      return { ...value, data: parsed }
                    }
                    if (value.status !== "completed" && !options.optional)
                      return yield* Effect.fail(new Error(`Task "${options.title}" ${value.status}: ${value.text}`))
                    return value
                  }).pipe(Effect.ensuring(Effect.sync(() => void (writes && writing--))))
                }),
              ),
            failed: (result) => (result.status === "completed" ? undefined : result.error),
          })
        },

        parallel: async <T>(branches: ReadonlyArray<() => Promise<T>>) => {
          guard()
          const base = key("parallel")
          const results: PromiseSettledResult<T>[] = new Array(branches.length)
          let next = 0
          const worker = async () => {
            while (next < branches.length) {
              const index = next++
              const branch = branches[index]!
              results[index] = await scope
                .run({ prefix: `${base}.${index}/` }, () => branch())
                .then(
                  (value) => ({ status: "fulfilled", value }) as const,
                  (reason: unknown) => ({ status: "rejected", reason }) as const,
                )
            }
          }
          await Promise.all(Array.from({ length: Math.min(cfg.maxParallel, branches.length) }, worker))
          const failed = results.find((result) => result.status === "rejected")
          if (failed) throw failed.reason
          return results.map((result) => (result as PromiseFulfilledResult<T>).value)
        },

        pipeline: async <T, R>(items: readonly T[], ...stages: ReadonlyArray<Api.PipelineStage>) => {
          guard()
          if (stages.length === 0) return items.map((item) => item as unknown as R)
          const base = key("pipeline")
          const results: R[] = new Array(items.length)
          let next = 0
          const worker = async () => {
            while (next < items.length) {
              const index = next++
              const item = items[index]
              let value: unknown = item
              for (const [stage, fn] of stages.entries()) {
                const current = value
                value = await scope.run({ prefix: `${base}.${index}/` }, () =>
                  step({
                    id: `${base}.${index}.${stage}`,
                    kind: "step",
                    title: `${base} stage ${stage + 1}`,
                    input: { stage, item },
                    exec: () => Effect.promise(() => Promise.resolve().then(() => fn(current, item, index))),
                  }),
                )
              }
              results[index] = value as R
            }
          }
          await Promise.all(Array.from({ length: Math.min(cfg.maxParallel, items.length) }, worker))
          return results
        },

        shell: (command, options) =>
          step({
            id: key("shell", options?.id),
            kind: "shell",
            title: options?.title ?? command,
            input: { command },
            exec: () => shell(command, options?.timeout),
          }),

        verify: (options) =>
          step<Api.VerifyResult>({
            id: key("verify", options.id),
            kind: "verify",
            title: `Verify: ${options.commands.join(" && ")}`,
            input: { commands: options.commands, proposed: options.proposed ?? false },
            exec: () =>
              Effect.gen(function* () {
                const checks: Api.Check[] = []
                for (const command of options.commands) {
                  if (options.proposed) {
                    const denied = yield* inLocation(
                      Permission.Service.use((permission) =>
                        permission.assert({
                          action: "shell",
                          resources: [command],
                          save: [command],
                          sessionID: run.sessionID,
                          ...(session.agent ? { agent: session.agent } : {}),
                          metadata: { workflow: run.workflow, runID: run.id, purpose: "verification" },
                        }),
                      ).pipe(
                        Effect.as(undefined),
                        Effect.catch((error) => Effect.succeed(message(error))),
                      ),
                    )
                    if (denied !== undefined) {
                      checks.push({ command, ok: false, code: -1, output: `Not run: ${denied}` })
                      break
                    }
                  }
                  const result = yield* shell(command, options.timeout)
                  checks.push({ command, ...result })
                  if (!result.ok) break
                }
                return { ok: checks.every((check) => check.ok), checks }
              }),
            failed: (result) =>
              result.ok
                ? undefined
                : `Failed: ${result.checks
                    .filter((check) => !check.ok)
                    .map((check) => check.command)
                    .join(", ")}`,
          }),

        approve: (options) => {
          const id = key("approve", options.id)
          const form = Form.ID.create()
          return step({
            id,
            kind: "approve",
            title: options.title,
            input: { title: options.title, message: options.message },
            exec: () =>
              Effect.gen(function* () {
                yield* updateRun(runID, { status: "waiting", reason: `Waiting for approval: ${options.title}` })
                yield* writeStep(runID, id, { state: "waiting" })
                const state = yield* inLocation(
                  Form.Service.use((forms) =>
                    forms
                      .ask({
                        id: form,
                        sessionID: run.sessionID,
                        title: options.title,
                        metadata: { kind: "workflow.approve", runID: run.id },
                        fields: [
                          {
                            key: "decision",
                            description: options.message,
                            type: "string",
                            required: true,
                            custom: false,
                            options: [
                              { value: "reject", label: "Reject" },
                              { value: "approve", label: "Approve" },
                            ],
                          },
                        ],
                      })
                      .pipe(Effect.onInterrupt(() => forms.cancel(form).pipe(Effect.ignore))),
                  ),
                ).pipe(Effect.orDie)
                if (state.status !== "answered") {
                  yield* pauseRun(runID, `Approval "${options.title}" was dismissed`)
                  return yield* Effect.interrupt
                }
                yield* updateRun(runID, { status: "running", reason: null })
                return state.answer.decision === "approve"
              }),
          })
        },

        criterion: (options) =>
          step({
            id: key("criterion", `criterion:${options.text}`),
            kind: "criterion",
            title: options.text,
            input: options,
            exec: () =>
              Effect.gen(function* () {
                const current = yield* sessions.get(run.sessionID)
                const found = fromMetadata(current.metadata)
                if (!found?.acceptance?.includes(options.text)) return undefined
                const evidence = {
                  ...found.evidence,
                  [options.text]: {
                    status: options.status,
                    evidence: options.evidence,
                    source: `workflow:${run.workflow}`,
                    time: Date.now(),
                  },
                }
                const next = { ...found, evidence }
                const met =
                  (next.acceptance?.length ?? 0) > 0 &&
                  next.acceptance!.every((text) => evidence[text]?.status === "met")
                yield* sessions.setMetadata({
                  sessionID: run.sessionID,
                  metadata: {
                    ...current.metadata,
                    goal: cfg.autoComplete && met ? { ...next, status: "completed" } : next,
                  },
                })
                return undefined
              }),
          }).then(() => undefined),

        message: (to, text) =>
          step({
            id: key("message"),
            kind: "message",
            title: `Message ${to}`,
            input: { to, text },
            exec: () =>
              Effect.gen(function* () {
                const target = to === "owner" ? run.sessionID : (to as SessionSchema.ID)
                yield* mailbox.send({
                  from: `workflow:${run.id}`,
                  to: target,
                  kind: to === "owner" ? "result" : "message",
                  text,
                  description: `Workflow ${run.workflow}`,
                  metadata: { runID: run.id },
                  resume: to === "owner" ? false : undefined,
                })
                return undefined
              }),
          }).then(() => undefined),

        step: <T>(id: string, fn: () => Promise<T>) =>
          step<T>({
            id,
            kind: "step",
            title: id,
            exec: () => Effect.promise(() => scope.run({ prefix: `${id}/` }, fn)),
          }),

        phase: (title) => {
          void step({
            id: declared.get(title)?.shift() ?? key(declared.size > 0 ? "extra-phase" : "phase"),
            kind: "phase",
            title,
            input: { title },
            exec: () => Effect.succeed(undefined),
          }).catch(() => {})
        },

        log: (text) => {
          void step({
            id: key("log"),
            kind: "log",
            title: text.slice(0, 200),
            input: { text },
            exec: () => Effect.succeed(undefined),
          }).catch(() => {})
        },

        fail: (reason) => {
          throw new Error(reason)
        },
      }

      const outcome = yield* Effect.promise(() =>
        Promise.resolve()
          .then(() => definition.run(ctx))
          .then(
            (value) => ({ ok: true as const, value }),
            (cause: unknown) => ({ ok: false as const, cause }),
          ),
      )
      const stop = stopping(runID)
      if (stop) return
      if (outcome.ok) {
        const value = outcome.value === undefined ? null : JSON.parse(JSON.stringify(outcome.value))
        yield* updateRun(runID, { status: "completed", result: value, reason: null, time_completed: Date.now() })
      } else {
        const error = message(outcome.cause)
        yield* updateRun(runID, {
          status: "failed",
          error,
          reason: outcome.cause instanceof StepFailed ? `Step ${outcome.cause.step} failed` : null,
          time_completed: Date.now(),
        })
        yield* mailbox.send({
          from: `workflow:${run.id}`,
          to: run.sessionID,
          kind: "result",
          text: `Workflow ${run.workflow} failed: ${error}`,
          description: `Workflow ${run.workflow}`,
          metadata: { runID: run.id },
          resume: false,
        })
      }
      const final = yield* readRun(runID).pipe(Effect.orDie)
      yield* hooks.forSession(final.sessionID, {
        event: "WorkflowStop",
        match: final.workflow,
        payload: { run: final },
      })
    })

    const load = (definition: Workflow.Definition) =>
      Effect.tryPromise({
        try: () => WorkflowLoader.load(definition),
        catch: (cause) =>
          new StartError({ message: `Could not load workflow "${definition.name}": ${message(cause)}` }),
      })

    const resolve = Effect.fnUntraced(function* (session: SessionSchema.Info, name: string) {
      const found = WorkflowLoader.list(roots(session)).find((item) => item.name === name)
      if (!found) return yield* new StartError({ message: `Unknown workflow: ${name}` })
      return yield* load(found)
    })

    // Starts a driver for a run whose row is already `running`. The run stays owned by this process until it settles.
    const launch = Effect.fnUntraced(function* (run: Run) {
      // A run that stored its script path (dynamic, project or global) loads from that file, so an edited or
      // generated script survives restarts and resumes.
      if (run.path) return yield* spawn(run, yield* load({ name: run.workflow, source: run.source, path: run.path }))
      const session = yield* sessions
        .get(run.sessionID)
        .pipe(Effect.mapError(() => new StartError({ message: "The run's session no longer exists" })))
      yield* spawn(run, yield* resolve(session, run.workflow))
    })

    const spawn = Effect.fnUntraced(function* (run: Run, definition: Api.Loaded) {
      const entry: Active = { controller: new AbortController() }
      active.set(run.id, entry)
      entry.fiber = yield* drive(run.id, definition).pipe(
        Effect.catchCause((cause) =>
          updateRun(run.id, { status: "failed", error: String(cause), time_completed: Date.now() }).pipe(Effect.asVoid),
        ),
        Effect.ensuring(Effect.sync(() => active.get(run.id) === entry && active.delete(run.id))),
        Effect.forkIn(runScope, { startImmediately: true }),
      )
    })

    // A session runs one workflow at a time; a paused run still holds the slot until it is resumed or cancelled.
    const busy = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, except?: RunID) {
      const rows = yield* db
        .select({ id: WorkflowRunTable.id, workflow: WorkflowRunTable.workflow, status: WorkflowRunTable.status })
        .from(WorkflowRunTable)
        .where(
          and(
            eq(WorkflowRunTable.session_id, sessionID),
            inArray(WorkflowRunTable.status, ["queued", "running", "waiting", "paused"]),
          ),
        )
        .all()
        .pipe(Effect.orDie)
      return rows.find((row) => row.id !== except)
    })

    const start: Interface["start"] = Effect.fn("Workflow.start")(function* (input) {
      const session = yield* sessions.get(input.sessionID)
      const holder = yield* busy(input.sessionID)
      if (holder)
        return yield* new StartError({
          message: `Workflow ${holder.workflow} is ${holder.status} in this session (${holder.id}); ${holder.status === "paused" ? "resume" : "pause"} or cancel it from the workflow page (ctrl+x p) first.`,
        })
      const source = input.script?.trim()
      const file = source ? undefined : input.path
      if (file && !existsSync(file)) return yield* new StartError({ message: `Workflow script not found: ${file}` })
      const id = Workflow.RunID.create()
      // A dynamic script is written before the run row exists, so a resume or a restart can load it again.
      const definition = source
        ? yield* Effect.gen(function* () {
            const written = path.join(global.data, "workflows", `${id}.ts`)
            yield* Effect.sync(() => {
              mkdirSync(path.dirname(written), { recursive: true })
              writeFileSync(written, source)
            })
            return yield* load({ name: "dynamic", source: "dynamic", path: written })
          })
        : file
          ? yield* load({ name: path.basename(file, path.extname(file)), source: "dynamic", path: file })
          : yield* resolve(session, input.workflow)
      const goal = fromMetadata(session.metadata)
      if (definition.inputRequired && !input.input?.trim() && (!goal || goal.status === "completed"))
        return yield* new StartError({ message: definition.inputRequired })
      const gate = yield* hooks.forSession(input.sessionID, {
        event: "WorkflowStart",
        match: definition.name,
        payload: { workflow: definition.name, input: input.input ?? "" },
      })
      if (gate.blocked) return yield* new StartError({ message: gate.reason ?? "Blocked by a WorkflowStart hook" })
      const now = Date.now()
      yield* db
        .insert(WorkflowRunTable)
        .values({
          id,
          session_id: input.sessionID,
          workflow: definition.name,
          source: definition.source,
          path: definition.path ?? null,
          input: input.input ?? null,
          status: "running",
          time_created: now,
          time_updated: now,
        })
        .run()
        .pipe(Effect.orDie)
      const run = yield* readRun(id).pipe(Effect.orDie)
      // Phases declared in `meta` exist before the run reaches them, so the UI shows the whole plan up front.
      for (const [index, item] of (definition.phases ?? []).entries())
        yield* writeStep(id, `phase#${index + 1}`, {
          kind: "phase",
          title: item.title,
          state: "pending",
          input: { title: item.title },
        })
      yield* bus.publish(Workflow.Event.RunUpdated, { run })
      yield* spawn(run, definition)
      return run
    })

    const save: Interface["save"] = Effect.fn("Workflow.save")(function* (input) {
      const run = yield* readRun(input.runID)
      if (!run.path) return yield* new StartError({ message: `Run ${run.id} has no script file to save.` })
      const session = yield* sessions.get(run.sessionID).pipe(Effect.mapError(() => new NotFoundError({ id: run.id })))
      const name = (input.name?.trim() || run.workflow).trim()
      if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/.test(name))
        return yield* new StartError({ message: `Invalid workflow name: ${name}` })
      const directory =
        input.scope === "global"
          ? path.join(global.config, "workflows")
          : path.join(WorkflowLoader.roots(session, global.config).project[0]!, ".supercode", "workflows")
      const target = path.join(
        directory,
        `${name}${run.path.endsWith(WorkflowDesign.SUFFIX) ? WorkflowDesign.SUFFIX : ".ts"}`,
      )
      const source = yield* Effect.tryPromise({
        try: () => Bun.file(run.path!).text(),
        catch: (cause) => new StartError({ message: `Could not read ${run.path}: ${message(cause)}` }),
      })
      yield* Effect.sync(() => {
        mkdirSync(directory, { recursive: true })
        writeFileSync(target, source)
      })
      return { name, source: input.scope === "global" ? "global" : "project", path: target }
    })

    const designDirs = (session: SessionSchema.Info) => [
      { dir: path.join(global.config, "workflows"), source: "global" as const },
      ...WorkflowLoader.roots(session, global.config).project.map((root) => ({
        dir: path.join(root, ".supercode", "workflows"),
        source: "project" as const,
      })),
    ]

    const designs: Interface["designs"] = Effect.fn("Workflow.designs")(function* (sessionID) {
      const session = yield* sessions.get(sessionID)
      return WorkflowDesign.list(designDirs(session))
    })

    const saveDesign: Interface["saveDesign"] = Effect.fn("Workflow.saveDesign")(function* (input) {
      const session = yield* sessions.get(input.sessionID)
      const issues = WorkflowDesign.validate(input.design)
      if (issues.length) return yield* new StartError({ message: issues.join("; ") })
      const dirs = designDirs(session)
      const dir = input.scope === "global" ? dirs[0]!.dir : dirs[1]!.dir
      const prev = WorkflowDesign.list(dirs).find((item) => item.name === input.design.name)
      if (input.expectedRevision !== undefined && (prev?.revision ?? 0) !== input.expectedRevision)
        return yield* new StateError({
          message: `Workflow ${input.design.name} is at revision ${prev?.revision ?? 0}, not ${input.expectedRevision}; reload before saving`,
        })
      const saved: Workflow.Design = {
        ...input.design,
        revision: (prev?.revision ?? 0) + 1,
        source: input.scope,
      }
      yield* Effect.sync(() => WorkflowDesign.write(dir, saved))
      return saved
    })

    const get: Interface["get"] = Effect.fn("Workflow.get")(function* (id) {
      const run = yield* readRun(id)
      const steps = yield* db
        .select()
        .from(WorkflowStepTable)
        .where(eq(WorkflowStepTable.run_id, id))
        .orderBy(asc(WorkflowStepTable.time_created))
        .all()
        .pipe(Effect.orDie)
      return { run, steps: steps.map(WorkflowStore.step) }
    })

    const list: Interface["list"] = Effect.fn("Workflow.list")(function* (input) {
      const rows = yield* db
        .select()
        .from(WorkflowRunTable)
        .where(
          and(
            input.sessionID ? eq(WorkflowRunTable.session_id, input.sessionID) : undefined,
            input.active ? inArray(WorkflowRunTable.status, ["queued", "running", "waiting", "paused"]) : undefined,
          ),
        )
        .orderBy(desc(WorkflowRunTable.time_created))
        .limit(input.limit ?? 50)
        .all()
        .pipe(Effect.orDie)
      return rows.map(WorkflowStore.run)
    })

    const halt = Effect.fnUntraced(function* (id: RunID, stop: "paused" | "cancelled") {
      const entry = active.get(id)
      if (!entry) return
      entry.stop = stop
      entry.controller.abort()
      if (entry.fiber) yield* Fiber.await(entry.fiber).pipe(Effect.timeout(STOP_WAIT), Effect.ignore)
    })

    const pauseRun = Effect.fnUntraced(function* (id: RunID, reason: string) {
      const run = yield* readRun(id)
      if (Workflow.terminal(run.status) || run.status === "paused") return run
      const entry = active.get(id)
      if (entry) entry.stop = "paused"
      const paused = yield* updateRun(id, { status: "paused", reason })
      if (entry) entry.controller.abort()
      return paused
    })

    const pause: Interface["pause"] = Effect.fn("Workflow.pause")(function* (id, reason) {
      const run = yield* pauseRun(id, reason ?? "Paused by the user")
      yield* halt(id, "paused")
      return run
    })

    const cancel: Interface["cancel"] = Effect.fn("Workflow.cancel")(function* (id) {
      const run = yield* readRun(id)
      if (Workflow.terminal(run.status)) return run
      const entry = active.get(id)
      if (entry) entry.stop = "cancelled"
      yield* updateRun(id, { status: "cancelled", reason: "Cancelled by the user", time_completed: Date.now() })
      yield* halt(id, "cancelled")
      yield* db
        .update(WorkflowStepTable)
        .set({ state: "cancelled", time_updated: Date.now() })
        .where(
          and(
            eq(WorkflowStepTable.run_id, id),
            inArray(WorkflowStepTable.state, ["pending", "running", "waiting", "interrupted"]),
          ),
        )
        .run()
        .pipe(Effect.orDie)
      const final = yield* readRun(id)
      yield* hooks.forSession(final.sessionID, {
        event: "WorkflowStop",
        match: final.workflow,
        payload: { run: final },
      })
      return final
    })

    const continueRun = Effect.fnUntraced(function* (id: RunID, from: ReadonlyArray<Workflow.Status>) {
      const run = yield* readRun(id)
      if (!from.includes(run.status))
        return yield* new StateError({
          message: `The run is ${run.status}; it can continue only when ${from.join(" or ")}`,
        })
      if (active.has(id)) yield* halt(id, "paused")
      if (active.has(id)) return yield* new StateError({ message: "The run is still stopping; try again shortly" })
      if (yield* busy(run.sessionID, id))
        return yield* new StateError({ message: "Another workflow holds this session; cancel it first" })
      const next = yield* updateRun(id, { status: "running", reason: null, error: null, time_completed: null })
      yield* launch(next).pipe(
        Effect.tapError((error) =>
          updateRun(id, { status: "failed", error: error.message, time_completed: Date.now() }),
        ),
      )
      return next
    })

    const interrupt: Interface["interrupt"] = Effect.fn("Workflow.interrupt")(function* (sessionID) {
      const running = (yield* list({ sessionID, active: true })).filter(
        (run) => run.status === "running" || run.status === "waiting" || run.status === "queued",
      )
      return yield* Effect.forEach(running, (run) => pause(run.id, "Interrupted by the user").pipe(Effect.orDie))
    })

    // A restart pauses every in-flight run; continuing them here is what makes a workflow survive a refresh.
    const resumeRestarted: Interface["resumeRestarted"] = Effect.gen(function* () {
      const rows = yield* WorkflowStore.pausedByRestart(db)
      yield* Effect.forEach(
        rows,
        (row) =>
          continueRun(row.id, ["paused"]).pipe(
            Effect.catch((cause) =>
              Effect.logWarning("failed to resume a workflow paused by a restart", { run: row.id, cause }),
            ),
          ),
        { discard: true },
      )
    })

    return Service.of({
      definitions,
      start,
      get,
      list,
      pause,
      resume: (id) => continueRun(id, ["paused", "waiting"]),
      retry: (id) => continueRun(id, ["failed"]),
      cancel,
      interrupt,
      resumeRestarted,
      save,
      designs,
      saveDesign,
    })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [
    Database.node,
    Bus.node,
    Session.node,
    LocationServiceMap.node,
    Mailbox.node,
    Task.node,
    LifecycleHooks.node,
    AppProcess.node,
    Global.node,
  ],
})
