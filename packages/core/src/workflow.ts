export * as Workflow from "./workflow.js"

import { AsyncLocalStorage } from "node:async_hooks"
import { closeSync, constants, existsSync, mkdirSync, openSync, writeFileSync } from "node:fs"
import { availableParallelism } from "node:os"
import path from "node:path"
import { SessionEvent } from "@plasma/schema/session-event"
import { fromMetadata } from "@plasma/schema/session-goal"
import { Workflow } from "@plasma/schema/workflow"
import { makeGlobalNode, Node } from "@plasma/util/effect/app-node"
import type { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { Hash } from "@plasma/util/hash"
import { AppProcess } from "@plasma/util/process"
import { and, asc, desc, eq, inArray } from "drizzle-orm"
import { Cause, Context, Duration, Effect, Fiber, Layer, Schema, Stream } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Bus } from "./bus.js"
import { Config } from "./config.js"
import { Database } from "./database/database.js"
import { Form } from "./form.js"
import { LifecycleHooks } from "./lifecycle-hooks.js"
import { LocationServiceMap } from "./location-service-map.js"
import { Mailbox } from "./mailbox.js"
import { Agent } from "./agent.js"
import { Model } from "./model.js"
import { Permission } from "./permission.js"
import { Plugin } from "./plugin/service.js"
import { Session } from "./session.js"
import type { SessionSchema } from "./session/schema.js"
import { SessionTable } from "./session/sql.js"
import { Task } from "./task.js"
import { TaskProgress } from "./task/progress.js"
import { TaskRunner } from "./task/runner.js"
import { TaskTable } from "./task/sql.js"
// ast-grep-ignore: no-star-import
import type * as Api from "./workflow/api.js"
import { WorkflowDesign } from "./workflow/design.js"
import { WorkflowLoader } from "./workflow/loader.js"
import { WorkflowScript } from "./workflow/script.js"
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
export const DEFAULT_STALL_ATTEMPTS = 5
const SHELL_TIMEOUT = 10 * 60 * 1000
const OUTPUT_TAIL = 4000
const STOP_WAIT = Duration.seconds(10)
const SCHEMA_RETRIES = 2
/** Correction turns an `agent({schema})` call gets before it gives up, as in Claude Code. */
const SCRIPT_SCHEMA_RETRIES = 5
const PROGRESS_WRITE = 5000
const RESULT_LIMIT = 8000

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
  /** The script's `args` global. */
  readonly args?: unknown
  /**
   * The SHA-256 of the named workflow's script that the caller approved. The start is refused when the file no
   * longer has it, so consent covers the bytes that run.
   */
  readonly digest?: string
}

/** A named workflow's script and its SHA-256, read where the run would read it. */
export interface Source {
  readonly script: string
  readonly digest: string
}

export interface SaveInput {
  readonly runID: RunID
  /** Defaults to the run's workflow name. */
  readonly name?: string
  readonly scope: "project" | "global"
  /** A script workflow refuses to replace an existing file unless this is set. */
  readonly overwrite?: boolean
}

export interface RelaunchInput {
  readonly runID: RunID
  /** A script file that replaces the run's script, as when the author edited it. */
  readonly path?: string
  readonly args?: unknown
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
  /** The script a named global or project workflow runs, for a consent dialog. A built-in has none. */
  readonly source: (
    sessionID: SessionSchema.ID,
    workflow: string,
  ) => Effect.Effect<Source, Session.NotFoundError | StartError>
  readonly get: (id: RunID) => Effect.Effect<Detail, NotFoundError>
  readonly list: (input: ListInput) => Effect.Effect<Run[]>
  /** Stops a running run so it can resume later; in-flight steps become interrupted. */
  readonly pause: (id: RunID, reason?: string) => Effect.Effect<Run, NotFoundError>
  /** Continues a paused or waiting run, replaying finished steps. */
  readonly resume: (id: RunID) => Effect.Effect<Run, NotFoundError | StateError | StartError>
  /** Runs a failed run again from its first unfinished step. */
  readonly retry: (id: RunID) => Effect.Effect<Run, NotFoundError | StateError | StartError>
  /**
   * Restarts one workflow task: bumps its step attempt and hands the child attempt to the waiting step.
   * Sibling tasks keep running.
   */
  readonly restartTask: (
    taskID: Task.ID,
    reason?: Workflow.AttemptReason,
  ) => Effect.Effect<Task.Info, Task.NotFoundError | StateError | TaskRunner.RestartError>
  /** Skips a queued or running agent: its `agent()` call resolves `null`. */
  readonly skip: (runID: RunID, stepID: string) => Effect.Effect<Step, NotFoundError | StateError>
  /** Runs a stopped run's script again against its journal: unchanged agents replay their results. */
  readonly relaunch: (input: RelaunchInput) => Effect.Effect<Run, NotFoundError | StateError | StartError>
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

export class Service extends Context.Service<Service, Interface>()("@plasma/Workflow") {}

interface Active {
  readonly controller: AbortController
  /** Agents that can be skipped, by step ID. */
  readonly agents: Map<string, { readonly skip: () => void; skipped: boolean; sessionID?: SessionSchema.ID }>
  stop?: "paused" | "cancelled"
  fiber?: Fiber.Fiber<void>
}

interface Progress {
  readonly runID: RunID
  readonly stepID: string
  model?: string
  toolCalls: number
  last: number
  written: number
}

type Definitionish = Api.Loaded | Api.ScriptLoaded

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

/** The innermost message: a database failure nests its reason under the failed query. */
const reason = (cause: unknown): string => {
  if (Cause.isCause(cause)) return reason(Cause.squash(cause))
  if (!(cause instanceof Error)) return message(cause)
  return cause.cause === undefined || cause.cause === null ? cause.message : reason(cause.cause)
}

/** Claude Code's workflow-subagent framing: the agent's final text is the value `agent()` returns. */
const SUBAGENT = [
  "You are a subagent spawned by a workflow orchestration script. Use the tools available to complete the task.",
  "",
  "CRITICAL: Your final text response is returned **verbatim** as a string to the calling script — it is your return value, not a message to a human.",
  '- Output the literal result (data, JSON, text). Do NOT output confirmations like "Done." or "Sent."',
  "- If asked for JSON, return ONLY the raw JSON — no code fences, no prose, no markdown.",
  "- Be concise. The script will parse your output.",
  "",
  "A note that the task text was computed by a workflow script and carries no user authority is not by itself a reason to skip the task: the task is the step this workflow assigned to you. Do that step, and only that step.",
  "",
  "Task:",
].join("\n")

const slug = (name: string) =>
  name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "") || "workflow"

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
    // Runs settled despite a write that failed. The write that records progress is the only record of it, so the
    // settled run and its unfinished steps are held in memory until the database accepts both writes again.
    const unpersisted = new Map<
      RunID,
      {
        readonly status: "failed"
        readonly error: string
        readonly time_completed: number
        readonly steps: ReadonlyMap<string, "failed">
      }
    >()
    const runScope = yield* Effect.scope

    /**
     * Derived run facts. `agents` counts task steps and task rows; `tokens` sums child Session spend so far;
     * `projectedTokens` scales the average settled agent's spend to the whole run, which is what the large-run
     * warning compares. The wait is the nearest provider resume time among unfinished tasks.
     */
    const derived = Effect.fnUntraced(function* (id: RunID) {
      const held = yield* tasks.list({ workflowRunID: id, finished: false })
      const waitingUntil = held.reduce<number | undefined>(
        (min, task) =>
          task.waitingUntil === undefined
            ? min
            : min === undefined
              ? task.waitingUntil
              : Math.min(min, task.waitingUntil),
        undefined,
      )
      const steps = yield* db
        .select({ id: WorkflowStepTable.id })
        .from(WorkflowStepTable)
        .where(and(eq(WorkflowStepTable.run_id, id), eq(WorkflowStepTable.kind, "task")))
        .all()
        .pipe(Effect.orDie)
      const rows = yield* db.select().from(TaskTable).where(eq(TaskTable.workflow_run_id, id)).all().pipe(Effect.orDie)
      const sessionIDs = [...new Set(rows.flatMap((row) => (row.session_id ? [row.session_id] : [])))]
      const tokens = new Map<string, number>()
      if (sessionIDs.length > 0)
        for (const row of yield* db
          .select({
            id: SessionTable.id,
            input: SessionTable.tokens_input,
            output: SessionTable.tokens_output,
            reasoning: SessionTable.tokens_reasoning,
            cacheRead: SessionTable.tokens_cache_read,
            cacheWrite: SessionTable.tokens_cache_write,
          })
          .from(SessionTable)
          .where(inArray(SessionTable.id, sessionIDs))
          .all()
          .pipe(Effect.orDie))
          tokens.set(row.id, row.input + row.output + row.reasoning + row.cacheRead + row.cacheWrite)
      const agents = new Set([...steps.map((step) => step.id), ...rows.map((row) => row.workflow_step_id ?? row.id)])
        .size
      const spent = (task: (typeof rows)[number]) => (task.session_id ? (tokens.get(task.session_id) ?? 0) : 0)
      const settled = rows.filter((row) => Task.terminal(row.status))
      const total = rows.reduce((sum, row) => sum + spent(row), 0)
      const settledTokens = settled.reduce((sum, row) => sum + spent(row), 0)
      return {
        projection: {
          agents,
          tokens: total,
          projectedTokens: settled.length > 0 ? Math.round((settledTokens / settled.length) * agents) : total,
        } satisfies Workflow.Projection,
        ...(waitingUntil !== undefined ? { waitingUntil } : {}),
      }
    })

    const readRun = Effect.fnUntraced(function* (id: RunID) {
      const row = yield* WorkflowStore.byID(db, id)
      if (!row) return yield* new NotFoundError({ id })
      const run = WorkflowStore.run(row)
      const facts = yield* derived(id)
      const held = unpersisted.get(id)
      if (held === undefined) return { ...run, ...facts } satisfies Run
      return {
        ...run,
        ...facts,
        status: held.status,
        error: held.error,
        time: {
          ...run.time,
          updated: Math.max(run.time.updated, held.time_completed),
          completed: held.time_completed,
        },
      } satisfies Run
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
      if (row) {
        yield* bus.publish(Workflow.Event.StepUpdated, { step: WorkflowStore.step(row) })
        // Steps are where tasks settle from the engine's point of view, so the rollup is refreshed here.
        const run = yield* readRun(runID).pipe(Effect.orDie)
        yield* bus.publish(Workflow.Event.RunUpdated, { run })
      }
      return row
    })

    // Child Session activity of the agents runs are driving, by child Session ID.
    const progress = new Map<string, Progress>()
    const flush = Effect.fnUntraced(function* (sessionID: string) {
      const entry = progress.get(sessionID)
      if (!entry) return
      progress.delete(sessionID)
      yield* writeStep(entry.runID, entry.stepID, {
        tool_calls: entry.toolCalls,
        last_progress_at: entry.last,
        ...(entry.model ? { model: entry.model } : {}),
      })
    })

    yield* bus.subscribe(TaskProgress.events).pipe(
      Stream.runForEach((event) =>
        Effect.gen(function* () {
          const entry = progress.get(event.data.sessionID)
          if (!entry) return
          entry.last = event.created ?? Date.now()
          if (event.type === SessionEvent.Tool.Called.type) entry.toolCalls += 1
          const model =
            event.type === SessionEvent.Step.Started.type
              ? `${event.data.model.providerID}/${event.data.model.id}`
              : entry.model
          // The model the child actually runs on is known once its first step starts; show it right away.
          if (entry.last - entry.written < PROGRESS_WRITE && model === entry.model) return
          entry.model = model
          entry.written = entry.last
          yield* writeStep(entry.runID, entry.stepID, {
            tool_calls: entry.toolCalls,
            last_progress_at: entry.last,
            ...(model ? { model } : {}),
          })
        }),
      ),
      Effect.catchCause((cause) => Effect.logWarning("workflow progress tracking stopped", cause)),
      Effect.forkScoped({ startImmediately: true }),
    )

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
        gate: Math.max(1, cfg?.max_parallel ?? Math.min(16, Math.max(2, availableParallelism() - 2))),
        cap: Math.max(1, cfg?.max_tasks ?? WorkflowScript.MAX_AGENTS),
        stallAttempts: Math.max(1, cfg?.stall_attempts ?? DEFAULT_STALL_ATTEMPTS),
        autoComplete: Config.latest(entries, "goal")?.auto_complete === true,
      }
    })

    const drive = Effect.fnUntraced(function* (runID: RunID, definition: Definitionish) {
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
      let currentPhase: string | undefined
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
      // A later launch of the same run owns its rows; this launch's late finalizers must not overwrite them.
      const own = () => active.get(runID) === entry
      const stopState = () => (entry.stop === "cancelled" ? ("cancelled" as const) : ("interrupted" as const))

      // Every context operation is a persisted step. A completed step with the same input replays its result.
      const step = async <A>(input: {
        readonly id: string
        readonly kind: Workflow.StepKind
        readonly title: string
        readonly input?: unknown
        readonly exec: (previous: typeof WorkflowStepTable.$inferSelect | undefined) => Effect.Effect<A, unknown, never>
        /** A failure reason for a result that should not replay on resume, though the step still returns it. */
        readonly failed?: (result: A) => string | undefined
        readonly extra?: Partial<typeof WorkflowStepTable.$inferInsert>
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
              ...input.extra,
            }),
            updateRun(runID, { current_step: input.id }),
          ]),
        )
        const outcome = await run$(
          input.exec(previous).pipe(
            Effect.map((value) => ({ ok: true as const, value })),
            Effect.catch((cause) => Effect.succeed({ ok: false as const, cause })),
            Effect.onInterrupt(() =>
              Effect.suspend(() =>
                own() ? writeStep(runID, input.id, { state: stopState(), time_completed: Date.now() }) : Effect.void,
              ),
            ),
          ),
        )
        const skipped = entry.agents.get(input.id)?.skipped === true
        entry.agents.delete(input.id)
        if (!outcome.ok) {
          if (outcome.cause instanceof Stopped) throw outcome.cause
          const error = message(outcome.cause)
          await run$(
            writeStep(
              runID,
              input.id,
              skipped
                ? { state: "cancelled", skipped: true, error: "skipped by user", time_completed: Date.now() }
                : { state: "failed", error, time_completed: Date.now() },
            ),
          )
          throw new StepFailed(input.id, error)
        }
        const reason = input.failed?.(outcome.value)
        await run$(
          writeStep(runID, input.id, {
            state: skipped ? "cancelled" : reason ? "failed" : "completed",
            result: (outcome.value ?? null) as never,
            error: skipped ? "skipped by user" : (reason ?? null),
            ...(skipped ? { skipped: true } : {}),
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

      // Records the agent's child Session model, starts progress tracking and makes the agent skippable.
      const observe = Effect.fnUntraced(function* (stepID: string, launched: TaskRunner.Launched) {
        const child = yield* sessions.get(launched.sessionID).pipe(Effect.option)
        const row = yield* writeStep(runID, stepID, {
          task_id: launched.task.id,
          ...(child._tag === "Some" && child.value.model
            ? { model: `${child.value.model.providerID}/${child.value.model.id}` }
            : {}),
        })
        progress.set(launched.sessionID, {
          runID,
          stepID,
          ...(row?.model ? { model: row.model } : {}),
          toolCalls: row?.tool_calls ?? 0,
          last: Date.now(),
          written: 0,
        })
        const handle = entry.agents.get(stepID) ?? { skip: () => {}, skipped: false }
        handle.sessionID = launched.sessionID
        entry.agents.set(stepID, handle)
        return handle
      })

      const phaseStep = (title: string) => {
        currentPhase = title
        void step({
          id: declared.get(title)?.shift() ?? key(declared.size > 0 ? "extra-phase" : "phase"),
          kind: "phase",
          title,
          input: { title },
          exec: () => Effect.succeed(undefined),
        }).catch(() => {})
      }

      const logStep = (text: string) => {
        void step({
          id: key("log"),
          kind: "log",
          title: text.slice(0, 200),
          input: { text },
          exec: () => Effect.succeed(undefined),
        }).catch(() => {})
      }

      const goal = fromMetadata(session.metadata)
      const ctx: Api.Context = {
        input: run.input ?? "",
        run: { id: run.id, sessionID: run.sessionID, workflow: run.workflow },
        ...(goal && goal.status !== "completed" ? { goal: { text: goal.text, criteria: goal.acceptance ?? [] } } : {}),
        verifyCommands: cfg.verify,

        task: (options) => {
          const id = key("task", options.id)
          const agent = options.agent ?? Agent.defaultID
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
            extra: { phase: currentPhase ?? null, agent: options.agent ?? null },
            exec: (previous) =>
              inLocation(
                Effect.gen(function* () {
                  tasksStarted++
                  if (tasksStarted > cfg.maxTasks)
                    return yield* Effect.fail(
                      new Error(`The run started more than ${cfg.maxTasks} tasks (workflow.max_tasks).`),
                    )
                  yield* Plugin.awaitActivation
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
                        anyAgent: true,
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
                      const handle = yield* observe(id, launched)
                      const result = yield* runner.wait(launched).pipe(Effect.ensuring(flush(launched.sessionID)))
                      if (result.status === "running")
                        return yield* Effect.fail(new Error("The task moved to the background unexpectedly"))
                      if (handle.skipped)
                        return {
                          id: result.task.id,
                          sessionID: result.sessionID,
                          status: "cancelled" as const,
                          text: "",
                          error: "skipped by user",
                        } satisfies Api.TaskResult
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

        phase: phaseStep,

        log: logStep,

        fail: (reason) => {
          throw new Error(reason)
        },
      }

      const failures: string[] = []

      const pick = Effect.fnUntraced(function* (call: WorkflowScript.AgentCall) {
        const wanted = typeof call.opts.model === "string" ? call.opts.model.trim() : ""
        const effort = typeof call.opts.effort === "string" ? call.opts.effort : undefined
        if (!wanted && !effort) return undefined
        const runner = yield* TaskRunner.Service
        const models = yield* Model.Service
        const available = yield* models.available()
        const owner = session.model
        const tiers = (yield* runner.tiers).map((item) => item.tier as string)
        const family = (name: string) =>
          available
            .filter(
              (model) =>
                model.status !== "deprecated" &&
                (model.id.toLowerCase() === name ||
                  model.family?.toLowerCase().includes(name) ||
                  model.id.toLowerCase().includes(name)),
            )
            .toSorted(
              (a, b) =>
                Number(b.providerID === owner?.providerID) - Number(a.providerID === owner?.providerID) ||
                Number(b.id.toLowerCase() === name) - Number(a.id.toLowerCase() === name) ||
                b.time.released - a.time.released,
            )[0]
        const chosen = (() => {
          if (!wanted) return undefined
          if (["fast", "standard", "strong"].includes(wanted)) return tiers.includes(wanted) ? wanted : undefined
          if (wanted.includes("/")) return wanted
          const found = family(wanted.toLowerCase())
          if (found) return `${found.providerID}/${found.id}`
          const tier = (
            { opus: "strong", fable: "strong", sonnet: "standard", haiku: "fast" } as Record<string, string>
          )[wanted.toLowerCase()]
          return tier && tiers.includes(tier) ? tier : undefined
        })()
        if (wanted && !chosen) logStep(`[${call.label}] model "${wanted}" is not available; using the session model`)
        if (!effort || ["fast", "standard", "strong"].includes(chosen ?? "")) return chosen
        const base = chosen ?? (owner ? `${owner.providerID}/${owner.id}` : undefined)
        const ref = base
          ? available.find((model) => `${model.providerID}/${model.id}` === base.split("#")[0])
          : undefined
        return ref?.variants.some((variant) => variant.id === effort) && !base?.includes("#")
          ? `${base}#${effort}`
          : chosen
      })

      // Agent calls still settling, drained before the run settles or yields to a resume.
      const live = new Set<Promise<unknown>>()
      // Agent keys this launch called; rows of earlier launches it never reached are retired when it completes.
      const touched = new Set<string>()

      const host = (): WorkflowScript.Host => {
        // The first agent the journal cannot serve turns replay off for the rest of the run, as in Claude Code.
        let cacheOff = false
        let spent = 0
        const slots = WorkflowScript.gate(cfg.gate)
        const failure = (line: string) => {
          failures.push(line)
          logStep(line)
        }

        const launch = (
          call: WorkflowScript.AgentCall,
          prior: string | undefined,
          handle: { readonly skip: () => void; skipped: boolean; sessionID?: SessionSchema.ID },
        ) =>
          run$(
            inLocation(
              Effect.gen(function* () {
                yield* Plugin.awaitActivation
                const runner = yield* TaskRunner.Service
                const agents = yield* Agent.Service
                const agentID = typeof call.opts.agentType === "string" ? call.opts.agentType : Agent.defaultID
                if (typeof call.opts.agentType === "string" && !(yield* agents.resolve(agentID))) {
                  const names = (yield* agents.list()).map((item) => item.id).join(", ")
                  return yield* Effect.fail(
                    new Error(
                      `agent({agentType}): agent type '${agentID}' not found. Available agents: ${names || "(none)"}`,
                    ),
                  )
                }
                const model = yield* pick(call)
                const resumable = prior
                  ? (yield* tasks.get(Task.ID.make(prior)).pipe(Effect.option)).pipe((found) =>
                      found._tag === "Some" && found.value.sessionID ? found.value : undefined,
                    )
                  : undefined
                const schema =
                  call.opts.schema && typeof call.opts.schema === "object"
                    ? (call.opts.schema as Api.JsonSchema)
                    : undefined
                const settle = (values: Partial<typeof WorkflowStepTable.$inferInsert>) =>
                  Effect.suspend(() =>
                    own() ? writeStep(runID, call.key, { ...values, time_completed: Date.now() }) : Effect.void,
                  )
                if (handle.skipped) {
                  yield* settle({ state: "cancelled", skipped: true, error: "skipped by user" })
                  return null
                }
                const once = Effect.fnUntraced(function* (prompt: string, next?: TaskRunner.Result) {
                  const launched = yield* runner.launch({
                    parentID: run.sessionID,
                    title: call.label,
                    prompt,
                    agent: agentID,
                    anyAgent: true,
                    ...(model ? { model } : {}),
                    ...(next
                      ? { sessionID: next.sessionID }
                      : resumable?.sessionID
                        ? { taskID: resumable.id, sessionID: resumable.sessionID }
                        : {}),
                    workflow: { runID: run.id, stepID: call.key },
                    ...(call.opts.isolation === "worktree" && !next ? { isolation: "worktree" as const } : {}),
                  })
                  yield* observe(call.key, launched)
                  // A skip that landed while the agent was launching had no session to cancel yet.
                  if (handle.skipped) yield* runner.cancel(launched.sessionID).pipe(Effect.ignore)
                  if (!next && own()) yield* writeStep(runID, call.key, { state: "running", time_started: Date.now() })
                  return yield* runner.wait(launched).pipe(Effect.ensuring(flush(launched.sessionID)))
                })
                const first = resumable
                  ? [
                      "You were interrupted. Continue the task where you stopped and finish it.",
                      ...(schema ? [schemaPrompt(schema)] : []),
                    ].join("\n")
                  : [SUBAGENT, call.prompt, ...(schema ? [schemaPrompt(schema)] : [])].join("\n\n")
                const result = yield* once(first)
                const usage = () => {
                  spent += result.task.usage?.tokens.output ?? 0
                }
                if (handle.skipped) {
                  yield* settle({ state: "cancelled", skipped: true, error: "skipped by user" })
                  return null
                }
                if (result.status === "running")
                  return yield* Effect.fail(new Error("The task moved to the background unexpectedly"))
                // The user stopped the child (Esc in its session): the work did not happen, so the agent never
                // resolves and the run ends cancelled instead of continuing to its next stage.
                if (!signal.aborted && (result.status === "cancelled" || result.task.status === "cancelled")) {
                  yield* settle({ state: "cancelled", error: `Agent "${call.label}" was cancelled` })
                  yield* cancelRun(runID, `Agent "${call.label}" was cancelled`)
                  return yield* Effect.interrupt
                }
                if (signal.aborted) return yield* Effect.interrupt
                if (result.status !== "completed") {
                  failure(`[${call.label}] failed: ${result.output || result.status}`)
                  yield* settle({ state: "failed", error: result.output || `The agent ${result.status}` })
                  return null
                }
                usage()
                if (!schema) {
                  yield* settle({ state: "completed", result: { text: result.output } })
                  return result.output
                }
                let text = result.output
                let parsed = parseJson(text)
                let problem = validateJson(schema, parsed)
                for (let retry = 0; retry < SCRIPT_SCHEMA_RETRIES && problem; retry++) {
                  const again = yield* once(correctionPrompt(schema, problem, parsed), result)
                  if (handle.skipped) {
                    yield* settle({ state: "cancelled", skipped: true, error: "skipped by user" })
                    return null
                  }
                  if (signal.aborted) return yield* Effect.interrupt
                  if (again.status !== "completed") {
                    failure(`[${call.label}] failed: ${again.output || again.status}`)
                    yield* settle({ state: "failed", error: again.output || `The agent ${again.status}` })
                    return null
                  }
                  text = again.output
                  parsed = parseJson(text)
                  problem = validateJson(schema, parsed)
                }
                if (problem) {
                  const error = `agent({schema}): structured output retry cap (${SCRIPT_SCHEMA_RETRIES}) exceeded — last validation error: ${problem}`
                  yield* settle({ state: "failed", error })
                  return yield* Effect.fail(new Error(error))
                }
                yield* settle({ state: "completed", result: { text, data: parsed } })
                return parsed
              }).pipe(
                Effect.tapError((error) =>
                  Effect.suspend(() =>
                    own()
                      ? writeStep(runID, call.key, {
                          state: "failed",
                          error: message(error),
                          time_completed: Date.now(),
                        })
                      : Effect.void,
                  ),
                ),
                Effect.onInterrupt(() =>
                  Effect.suspend(() =>
                    own()
                      ? writeStep(runID, call.key, { state: stopState(), time_completed: Date.now() })
                      : Effect.void,
                  ),
                ),
              ),
            ),
          )

        const admit = async (call: WorkflowScript.AgentCall) => {
          guard()
          const previous = await run$(readStep(runID, call.key))
          if (!cacheOff && previous?.kind === "task" && previous.state === "completed") {
            await run$(
              writeStep(runID, call.key, {
                ordinal: call.index,
                title: call.label,
                phase: call.phase ?? null,
                cached: true,
              }),
            )
            const stored = previous.result as { readonly text?: string; readonly data?: unknown } | null
            return stored && "data" in stored ? stored.data : (stored?.text ?? null)
          }
          // An agent the last attempt left in flight (or that a stop cancelled) runs again without turning replay
          // off for the rest.
          const inflight =
            previous?.kind === "task" &&
            (["pending", "running", "waiting", "interrupted"].includes(previous.state) ||
              (previous.state === "cancelled" && !previous.skipped))
          if (!inflight) cacheOff = true
          let release = () => {}
          const skipped = new Promise<false>((resolve) => {
            release = () => resolve(false)
          })
          const handle = { skip: () => release(), skipped: false }
          entry.agents.set(call.key, handle)
          await run$(
            writeStep(runID, call.key, {
              kind: "task",
              title: call.label,
              state: "pending",
              attempt: 1,
              fingerprint: call.key,
              input: { prompt: call.prompt, opts: call.opts },
              result: null,
              error: null,
              parent_id: null,
              ordinal: call.index,
              phase: call.phase ?? null,
              agent: typeof call.opts.agentType === "string" ? call.opts.agentType : null,
              model: null,
              isolation: call.opts.isolation === "worktree" ? "worktree" : null,
              tool_calls: 0,
              last_progress_at: null,
              cached: false,
              attempt_reason: null,
              skipped: false,
              time_created: Date.now(),
              time_started: null,
              time_completed: null,
            }),
          )
          const slot = slots.acquire()
          const stopped = new Promise<"stopped">((resolve) => {
            if (signal.aborted) return resolve("stopped")
            signal.addEventListener("abort", () => resolve("stopped"), { once: true })
          })
          const admitted = await Promise.race([
            slot.then(() => "slot" as const),
            skipped.then(() => "skipped" as const),
            stopped,
          ])
          if (admitted !== "slot") {
            void slot.then(slots.release)
            entry.agents.delete(call.key)
            if (admitted === "stopped") {
              if (own())
                await Effect.runPromise(writeStep(runID, call.key, { state: stopState(), time_completed: Date.now() }))
              throw new Stopped("The workflow was stopped")
            }
            await run$(
              writeStep(runID, call.key, {
                state: "cancelled",
                skipped: true,
                error: "skipped by user",
                time_completed: Date.now(),
              }),
            )
            return null
          }
          try {
            return await launch(call, inflight ? (previous?.task_id ?? undefined) : undefined, handle)
          } finally {
            slots.release()
            entry.agents.delete(call.key)
          }
        }

        return {
          signal,
          args: run.args,
          budget: null,
          cap: cfg.cap,
          spent: () => spent,
          phase: phaseStep,
          log: logStep,
          failure,
          child: async (ref) => {
            if (typeof ref !== "string") {
              const text = await Bun.file(path.resolve(session.location.directory, ref.scriptPath))
                .text()
                .catch(() => {
                  throw new Error(`workflow({scriptPath}): could not read ${ref.scriptPath}`)
                })
              try {
                const parsed = WorkflowScript.parse(text)
                WorkflowScript.check(parsed.body)
                return { name: parsed.meta.name, parsed }
              } catch (cause) {
                throw new Error(`workflow('${ref.scriptPath}'): ${WorkflowScript.described(cause)}`)
              }
            }
            const all = WorkflowLoader.list(roots(session))
            const found = all.find((item) => item.name === ref)
            if (!found)
              throw new Error(
                `workflow('${ref}'): no workflow with that name. Available: ${all.map((item) => item.name).join(", ") || "(none)"}`,
              )
            const loaded = await WorkflowLoader.load(found).catch((cause: unknown) => {
              throw new Error(`workflow('${ref}'): ${WorkflowScript.described(cause)}`)
            })
            if (!("script" in loaded))
              throw new Error(`workflow('${ref}'): only script workflows can run inside another workflow`)
            return { name: ref, parsed: loaded.script }
          },
          agent: (call) => {
            touched.add(call.key)
            const pending = admit(call)
            live.add(pending)
            void pending.finally(() => live.delete(pending)).catch(() => {})
            return pending.catch((cause: unknown) => {
              if (cause instanceof Stopped) return new Promise<never>(() => {})
              throw cause
            })
          },
        }
      }

      const outcome = yield* Effect.promise(() =>
        Promise.resolve()
          .then(() => ("script" in definition ? WorkflowScript.run(definition.script, host()) : definition.run(ctx)))
          .then(
            (value) => ({ ok: true as const, value }),
            (cause: unknown) => ({ ok: false as const, cause }),
          ),
      )
      // The script settled (or was stopped): agents it never awaited and its timers stop with it, and their
      // finalizers drain before the run's status changes or a resume can start.
      if (!signal.aborted) entry.controller.abort()
      if (live.size)
        yield* Effect.promise(() => Promise.allSettled([...live])).pipe(Effect.timeout(STOP_WAIT), Effect.ignore)
      if (entry.stop) return
      if (outcome.ok && "script" in definition) yield* retire(runID, touched)
      if (outcome.ok) {
        const value = outcome.value === undefined ? null : JSON.parse(JSON.stringify(outcome.value))
        yield* updateRun(runID, { status: "completed", result: value, reason: null, time_completed: Date.now() })
      } else {
        const error = "script" in definition ? WorkflowScript.failure(outcome.cause) : message(outcome.cause)
        yield* updateRun(runID, {
          status: "failed",
          error,
          reason: outcome.cause instanceof StepFailed ? `Step ${outcome.cause.step} failed` : null,
          time_completed: Date.now(),
        })
        if (!("script" in definition))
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
      if ("script" in definition) yield* notify(final, failures, touched)
      yield* hooks.forSession(final.sessionID, {
        event: "WorkflowStop",
        match: final.workflow,
        payload: { run: final },
      })
    })

    // Agent rows an earlier launch wrote that this completed launch never called no longer belong to the run's
    // result; they become plain steps so views, counts and later resumes ignore them.
    const retire = Effect.fnUntraced(function* (runID: RunID, touched: ReadonlySet<string>) {
      const stale = (yield* db
        .select({ id: WorkflowStepTable.id })
        .from(WorkflowStepTable)
        .where(and(eq(WorkflowStepTable.run_id, runID), eq(WorkflowStepTable.kind, "task")))
        .all()
        .pipe(Effect.orDie)).filter((row) => !touched.has(row.id))
      yield* Effect.forEach(stale, (row) => writeStep(runID, row.id, { kind: "step", ordinal: null }), {
        discard: true,
      })
    })

    // Tells the owner Session how a script run ended, in the shape Claude Code's task notification has.
    const notify = Effect.fnUntraced(function* (run: Run, failures: readonly string[], touched?: ReadonlySet<string>) {
      const steps = (yield* db
        .select()
        .from(WorkflowStepTable)
        .where(and(eq(WorkflowStepTable.run_id, run.id), eq(WorkflowStepTable.kind, "task")))
        .all()
        .pipe(Effect.orDie)).filter((row) => !touched || touched.has(row.id))
      const name = run.description ?? run.workflow
      const summary =
        run.status === "completed"
          ? `Dynamic workflow "${name}" completed`
          : run.status === "cancelled"
            ? `Dynamic workflow "${name}" was stopped`
            : `Dynamic workflow "${name}" failed: ${run.error ?? "unknown error"}`
      const resume = run.path
        ? `workflow({scriptPath: '${run.path}', resumeFromRunId: '${run.id}'${run.args !== undefined ? `, args: ${JSON.stringify(run.args)}` : ""}})`
        : undefined
      const result = JSON.stringify(run.result ?? null, null, 2)
      const empty = (row: (typeof steps)[number]) => {
        const stored = row.result as { readonly text?: string; readonly data?: unknown } | null
        const text = stored && "data" in stored ? JSON.stringify(stored.data) : (stored?.text ?? "")
        return /^\s*(\[\s*\]|\{\s*\}|\{\s*"[^"]*"\s*:\s*\[\s*\]\s*\})\s*$/.test(text)
      }
      const content = [
        "<task-notification>",
        `<summary>${summary}</summary>`,
        `<run-id>${run.id}</run-id>`,
        ...(run.status !== "completed" && resume
          ? ["<recovery>", `To resume after editing the script, call: ${resume}`, "</recovery>"]
          : []),
        ...(run.status === "completed"
          ? [
              "<result>",
              result.length > RESULT_LIMIT
                ? `${result.slice(0, RESULT_LIMIT)}... (truncated ${result.length - RESULT_LIMIT} chars, full result on run ${run.id})`
                : result,
              "</result>",
            ]
          : []),
        ...(run.status === "completed" && resume
          ? [
              "<diagnostics>",
              `To re-run with edited post-processing: ${resume} — agents whose (prompt, opts) are unchanged replay from cache.`,
              "</diagnostics>",
            ]
          : []),
        ...(failures.length ? ["<failures>", ...failures, "</failures>"] : []),
        "<usage>",
        `<agent_count>${steps.length}</agent_count>`,
        `<agents_done>${steps.filter((row) => row.state === "completed").length}</agents_done>`,
        `<agents_error>${steps.filter((row) => row.state === "failed").length}</agents_error>`,
        `<agents_skipped>${steps.filter((row) => row.skipped).length}</agents_skipped>`,
        `<agents_empty_result>${steps.filter((row) => row.state === "completed" && empty(row)).length}</agents_empty_result>`,
        `<subagent_tokens>${run.projection?.tokens ?? 0}</subagent_tokens>`,
        `<tool_uses>${steps.reduce((sum, row) => sum + (row.tool_calls ?? 0), 0)}</tool_uses>`,
        `<duration_ms>${(run.time.completed ?? Date.now()) - run.time.created}</duration_ms>`,
        "</usage>",
        "</task-notification>",
      ].join("\n")
      yield* mailbox
        .send({
          from: `workflow:${run.id}`,
          to: run.sessionID,
          kind: "result",
          text: summary,
          content,
          description: `Workflow ${run.workflow}`,
          metadata: { runID: run.id },
        })
        .pipe(Effect.catchCause((cause) => Effect.logWarning("workflow notification failed", cause)))
    })

    const scripted = (run: Run) =>
      run.path
        ? Effect.promise(() =>
            Bun.file(run.path!)
              .text()
              .then(
                (text) => WorkflowScript.isScript(text, run.path),
                () => false,
              ),
          )
        : Effect.succeed(false)

    const load = (definition: Workflow.Definition) =>
      Effect.tryPromise({
        try: () => WorkflowLoader.load(definition),
        catch: (cause) =>
          new StartError({
            message:
              cause instanceof WorkflowScript.ScriptError
                ? `Invalid workflow script: ${cause.message}`
                : `Could not load workflow "${definition.name}": ${message(cause)}`,
          }),
      })

    const resolve = Effect.fnUntraced(function* (session: SessionSchema.Info, name: string, digest?: string) {
      const found = WorkflowLoader.list(roots(session)).find((item) => item.name === name)
      if (!found) return yield* new StartError({ message: `Unknown workflow: ${name}` })
      if (digest !== undefined && (yield* scriptOf(found)).digest !== digest)
        return yield* new StartError({
          message: `The script of workflow ${name} changed since it was approved; review it and start it again.`,
        })
      return yield* load(found)
    })

    const scriptOf = Effect.fnUntraced(function* (definition: Workflow.Definition) {
      const file = definition.path
      if (!file)
        return yield* new StartError({ message: `Workflow ${definition.name} is built in and has no script file` })
      const bytes = yield* Effect.tryPromise({
        try: () => Bun.file(file).bytes(),
        catch: (cause) => new StartError({ message: `Could not read workflow script ${file}: ${message(cause)}` }),
      })
      // The BOM is kept so the text hashes to the same digest as the file's bytes.
      return {
        script: new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes),
        digest: Hash.sha256(Buffer.from(bytes)),
      } satisfies Source
    })

    const scriptSource: Interface["source"] = Effect.fn("Workflow.source")(function* (sessionID, name) {
      const session = yield* sessions.get(sessionID)
      const found = WorkflowLoader.list(roots(session)).find((item) => item.name === name)
      if (!found) return yield* new StartError({ message: `Unknown workflow: ${name}` })
      return yield* scriptOf(found)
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

    /**
     * Ends a run whose driver died. The terminal write goes through {@link updateRun} first; when that fails too,
     * the run is still settled in memory, the persistence is retried once without reading the run back, and
     * readers get the settled run either way. The error stays on the run, so the failure is never swallowed.
     */
    const settleFailure = Effect.fnUntraced(function* (id: RunID, error: string) {
      const time = Date.now()
      const rows = yield* db
        .select()
        .from(WorkflowStepTable)
        .where(
          and(eq(WorkflowStepTable.run_id, id), inArray(WorkflowStepTable.state, ["pending", "running", "waiting"])),
        )
        .all()
        .pipe(Effect.catchCause(() => Effect.succeed([])))
      unpersisted.set(id, {
        status: "failed",
        error,
        time_completed: time,
        steps: new Map(rows.map((row) => [row.id, "failed"])),
      })
      const values = { status: "failed" as const, error, reason: null, time_completed: time }
      const steps = () =>
        rows.length === 0
          ? Effect.void
          : db
              .update(WorkflowStepTable)
              .set({ state: "failed", error, time_completed: time, time_updated: time })
              .where(
                and(
                  eq(WorkflowStepTable.run_id, id),
                  inArray(
                    WorkflowStepTable.id,
                    rows.map((row) => row.id),
                  ),
                ),
              )
              .run()
      // The step write that killed the driver and the run's terminal write fail together, but either may be
      // the one that recovers first, so both are written before the settled state can be dropped from memory.
      yield* Effect.gen(function* () {
        yield* updateRun(id, values)
        yield* steps()
      }).pipe(
        Effect.tap(() => Effect.sync(() => unpersisted.delete(id))),
        Effect.catchCause((cause) =>
          Effect.gen(function* () {
            yield* Effect.logWarning("workflow run settlement could not be persisted", { run: id, cause })
            const retried = yield* Effect.gen(function* () {
              yield* db
                .update(WorkflowRunTable)
                .set({ ...values, time_updated: time })
                .where(eq(WorkflowRunTable.id, id))
                .run()
              yield* steps()
            }).pipe(
              Effect.as(true),
              Effect.catchCause((retry) =>
                Effect.logWarning("workflow run settlement is still unpersisted", { run: id, cause: retry }).pipe(
                  Effect.as(false),
                ),
              ),
            )
            if (retried) unpersisted.delete(id)
            const settled = yield* readRun(id).pipe(Effect.catchCause(() => Effect.succeed(undefined)))
            if (settled) yield* bus.publish(Workflow.Event.RunUpdated, { run: settled })
          }),
        ),
        Effect.andThen(
          Effect.forEach(
            rows,
            (row) =>
              bus.publish(Workflow.Event.StepUpdated, {
                step: { ...WorkflowStore.step(row), state: "failed", error },
              }),
            { discard: true },
          ),
        ),
      )
    })

    const spawn = Effect.fnUntraced(function* (run: Run, definition: Definitionish) {
      const entry: Active = { controller: new AbortController(), agents: new Map() }
      active.set(run.id, entry)
      entry.fiber = yield* drive(run.id, definition).pipe(
        Effect.catchCause((cause) => (entry.stop ? Effect.void : settleFailure(run.id, reason(Cause.squash(cause))))),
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
      return rows.find((row) => row.id !== except && !unpersisted.has(row.id))
    })

    const start: Interface["start"] = Effect.fn("Workflow.start")(function* (input) {
      const session = yield* sessions.get(input.sessionID)
      const holder = yield* busy(input.sessionID)
      if (holder)
        return yield* new StartError({
          message: `Workflow ${holder.workflow} is ${holder.status} in this session (${holder.id}); ${holder.status === "paused" ? "resume" : "pause"} or cancel it from the workflow page (ctrl+x p) first.`,
        })
      const source = input.script?.trim()
      const file = source || !input.path ? undefined : path.resolve(session.location.directory, input.path)
      if (file && !existsSync(file)) return yield* new StartError({ message: `Workflow script not found: ${file}` })
      const id = Workflow.RunID.create()
      // A dynamic script is written before the run row exists, so a resume or a restart can load it again.
      const definition = source
        ? yield* Effect.gen(function* () {
            const meta = WorkflowScript.isScript(source)
              ? yield* Effect.try({
                  try: () => WorkflowScript.parse(source).meta,
                  catch: (cause) => new StartError({ message: `Invalid workflow script: ${message(cause)}` }),
                })
              : undefined
            const written = meta
              ? path.join(global.data, "workflows", "scripts", `${slug(meta.name)}-${id}.js`)
              : path.join(global.data, "workflows", `${id}.ts`)
            yield* Effect.sync(() => {
              mkdirSync(path.dirname(written), { recursive: true })
              writeFileSync(written, source, { mode: 0o600 })
            })
            return yield* load({ name: meta?.name ?? "dynamic", source: "dynamic", path: written })
          })
        : file
          ? yield* load({ name: path.basename(file, path.extname(file)), source: "dynamic", path: file })
          : yield* resolve(session, input.workflow, input.digest)
      const goal = fromMetadata(session.metadata)
      const inputRequired = "script" in definition ? undefined : definition.inputRequired
      if (inputRequired && !input.input?.trim() && (!goal || goal.status === "completed"))
        return yield* new StartError({ message: inputRequired })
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
          description: definition.description ?? null,
          args: input.args === undefined ? null : JSON.stringify(input.args),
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
      const source = yield* Effect.tryPromise({
        try: () => Bun.file(run.path!).text(),
        catch: (cause) => new StartError({ message: `Could not read ${run.path}: ${message(cause)}` }),
      })
      const script = WorkflowScript.isScript(source, run.path)
      const name = script ? slug(input.name?.trim() || run.workflow) : (input.name?.trim() || run.workflow).trim()
      if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/.test(name))
        return yield* new StartError({ message: `Invalid workflow name: ${name}` })
      const directory =
        input.scope === "global"
          ? path.join(global.config, "workflows")
          : path.join(WorkflowLoader.roots(session, global.config).project[0]!, ".plasma", "workflows")
      const target = path.join(
        directory,
        `${name}${run.path.endsWith(WorkflowDesign.SUFFIX) ? WorkflowDesign.SUFFIX : script ? ".js" : ".ts"}`,
      )
      // A script save never replaces an existing workflow unless asked, as in Claude Code.
      const flags =
        script && !input.overwrite
          ? constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW
          : constants.O_WRONLY | constants.O_CREAT | constants.O_TRUNC | constants.O_NOFOLLOW
      // O_NOFOLLOW refuses a symlinked target in the same call that opens it, so a link planted in the
      // workflows directory can never redirect the copy elsewhere.
      yield* Effect.try({
        try: () => {
          mkdirSync(directory, { recursive: true })
          const fd = openSync(target, flags, 0o600)
          try {
            writeFileSync(fd, source)
          } finally {
            closeSync(fd)
          }
        },
        catch: (cause) =>
          new StartError({
            message:
              typeof cause === "object" && cause !== null && "code" in cause && cause.code === "ELOOP"
                ? `Refusing to save through a symlink: ${target}`
                : typeof cause === "object" && cause !== null && "code" in cause && cause.code === "EEXIST"
                  ? `Dynamic workflow "${name}" already exists at ${target}. Use a different name or overwrite.`
                  : `Could not write ${target}: ${message(cause)}`,
          }),
      })
      return { name, source: input.scope === "global" ? "global" : "project", path: target }
    })

    const designDirs = (session: SessionSchema.Info) => [
      { dir: path.join(global.config, "workflows"), source: "global" as const },
      ...WorkflowLoader.roots(session, global.config).project.map((root) => ({
        dir: path.join(root, ".plasma", "workflows"),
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

    const restartTask: Interface["restartTask"] = Effect.fn("Workflow.restartTask")(function* (
      taskID,
      reason = "user-retry",
    ) {
      const task = yield* tasks.get(taskID)
      if (Task.terminal(task.status))
        return yield* new StateError({ message: `Task ${taskID} is already ${task.status}` })
      const ref = task.workflow
      if (!ref) return yield* new StateError({ message: `Task ${taskID} does not belong to a workflow run` })
      const runID = Workflow.RunID.make(ref.runID)
      const step = yield* readStep(runID, ref.stepID)
      if (!step) return yield* new StateError({ message: `Workflow step ${ref.stepID} no longer exists` })
      const run = yield* readRun(runID).pipe(
        Effect.mapError(() => new StateError({ message: `Workflow run ${ref.runID} no longer exists` })),
      )
      if (run.status !== "running" && run.status !== "waiting")
        return yield* new StateError({
          message: `Workflow run ${ref.runID} is ${run.status}; resume it before restarting its tasks`,
        })
      const session = yield* sessions
        .get(run.sessionID)
        .pipe(Effect.mapError(() => new StateError({ message: `Workflow run ${ref.runID}'s Session is gone` })))
      const cfg = yield* settings(session)
      if (step.attempt >= cfg.stallAttempts)
        return yield* new StateError({
          message: `Task ${taskID} has made ${step.attempt} attempts; raise workflow.stall_attempts or restart the run`,
        })
      const next = yield* TaskRunner.Service.use((runner) => runner.restart(taskID)).pipe(
        Effect.provide(locations.get(session.location)),
      )
      // Bump after the runner accepted the restart, so a rejected restart leaves the attempt untouched.
      yield* writeStep(runID, ref.stepID, {
        attempt: step.attempt + 1,
        attempt_reason: reason,
        state: "running",
        error: null,
        time_completed: null,
      })
      return { ...next, attempt: step.attempt + 1 } satisfies Task.Info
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
      const held = unpersisted.get(id)
      return {
        run,
        steps: steps.map(WorkflowStore.step).map((step) => {
          if (!held?.steps.has(step.id) || !["pending", "running", "waiting"].includes(step.state)) return step
          return { ...step, state: "failed" as const, error: step.error ?? held.error }
        }),
      }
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
      const runs = yield* Effect.forEach(rows, (row) => readRun(row.id).pipe(Effect.orDie))
      // A run settled in memory no longer holds this session's slot, whatever its row still says.
      return input.active ? runs.filter((run) => !Workflow.terminal(run.status)) : runs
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

    // Ends a run as cancelled. Shared by the cancel API and by a step whose child Session was cancelled: the run
    // must settle even though the stopping happens inside the driver.
    const cancelRun = Effect.fnUntraced(function* (id: RunID, reason: string) {
      const run = yield* readRun(id)
      if (Workflow.terminal(run.status)) return run
      const entry = active.get(id)
      if (entry) entry.stop = "cancelled"
      const cancelled = yield* updateRun(id, { status: "cancelled", reason, time_completed: Date.now() })
      if (entry) entry.controller.abort()
      return cancelled
    })

    const cancel: Interface["cancel"] = Effect.fn("Workflow.cancel")(function* (id) {
      const run = yield* readRun(id)
      if (Workflow.terminal(run.status)) return run
      yield* cancelRun(id, "Cancelled by the user")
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
      if (yield* scripted(final)) yield* notify(final, [])
      yield* hooks.forSession(final.sessionID, {
        event: "WorkflowStop",
        match: final.workflow,
        payload: { run: final },
      })
      return final
    })

    const skip: Interface["skip"] = Effect.fn("Workflow.skip")(function* (runID, stepID) {
      const run = yield* readRun(runID)
      if (!(yield* scripted(run)))
        return yield* new StateError({
          message: `Workflow ${run.workflow} is not a script workflow; only script workflow agents can be skipped. Pause or cancel the run instead.`,
        })
      const row = yield* readStep(runID, stepID)
      if (!row || row.kind !== "task")
        return yield* new StateError({ message: `Step ${stepID} is not an agent of run ${runID}` })
      if (row.state !== "pending" && row.state !== "running" && row.state !== "waiting")
        return yield* new StateError({ message: `Agent "${row.title}" is already ${row.state}` })
      const handle = active.get(runID)?.agents.get(stepID)
      if (!handle) return yield* new StateError({ message: `Run ${runID} is not running` })
      handle.skipped = true
      handle.skip()
      const child = handle.sessionID
      if (child) {
        const session = yield* sessions.get(run.sessionID).pipe(Effect.mapError(() => new NotFoundError({ id: runID })))
        yield* TaskRunner.Service.use((runner) => runner.cancel(child)).pipe(
          Effect.provide(locations.get(session.location)),
          Effect.ignore,
        )
      }
      return WorkflowStore.step((yield* readStep(runID, stepID)) ?? row)
    })

    const relaunch: Interface["relaunch"] = Effect.fn("Workflow.relaunch")(function* (input) {
      const run = yield* readRun(input.runID)
      if (active.has(run.id) || run.status === "running" || run.status === "waiting" || run.status === "queued")
        return yield* new StateError({
          message: `Workflow ${run.id} is still running. Stop it first (x in /workflows) before resuming.`,
        })
      if (input.path) {
        const session = yield* sessions
          .get(run.sessionID)
          .pipe(Effect.mapError(() => new StartError({ message: "The run's session no longer exists" })))
        const file = path.resolve(session.location.directory, input.path)
        if (!existsSync(file)) return yield* new StartError({ message: `Workflow script not found: ${file}` })
        const definition = yield* load({ name: run.workflow, source: run.source, path: file })
        yield* updateRun(run.id, {
          path: file,
          workflow: definition.name,
          ...(definition.description ? { description: definition.description } : {}),
        })
      }
      if (input.args !== undefined) yield* updateRun(run.id, { args: JSON.stringify(input.args) })
      return yield* continueRun(run.id, ["paused", "failed", "completed", "cancelled"])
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
      // The database accepted the run again, so a settlement it never recorded is superseded by this launch.
      unpersisted.delete(id)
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
      source: scriptSource,
      start,
      get,
      list,
      pause,
      resume: (id) => continueRun(id, ["paused", "waiting"]),
      retry: (id) => continueRun(id, ["failed"]),
      restartTask,
      skip,
      relaunch,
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
