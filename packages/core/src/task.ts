export * as Task from "./task.js"

import { Task } from "@supercode/schema/task"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { and, desc, eq, inArray, isNotNull, isNull, or } from "drizzle-orm"
import { Context, Deferred, Duration, Effect, Layer, Schema } from "effect"
import { Bus } from "./bus.js"
import { Database } from "./database/database.js"
import { LifecycleHooks } from "./lifecycle-hooks.js"
import type { SessionSchema } from "./session/schema.js"
import { TaskTable } from "./task/sql.js"

export const ID = Task.ID
export type ID = Task.ID
export const Status = Task.Status
export type Status = Task.Status
export type Info = Task.Info
export const Event = Task.Event
export const terminal = Task.terminal

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("Task.NotFoundError", {
  id: Schema.String,
}) {}

/** A transition the task's current state does not allow, or one a lifecycle hook blocked. */
export class TransitionError extends Schema.TaggedError<TransitionError>()("Task.TransitionError", {
  id: Schema.String,
  message: Schema.String,
}) {}

export interface CreateInput {
  readonly title: string
  readonly description?: string
  readonly parentID: SessionSchema.ID
  readonly sessionID?: SessionSchema.ID
  readonly owner?: string
  readonly dependencies?: readonly ID[]
  readonly agent?: string
  readonly model?: string
  readonly background?: boolean
  readonly isolation?: Task.Isolation
  readonly workflow?: Task.WorkflowRef
  readonly teamID?: string
  /** Starts the task as running, for work the runtime begins right away. */
  readonly running?: boolean
  /** Runtime launch installs its cleanup before running the interruptible start hook. */
  readonly deferStarted?: boolean
}

export interface ListInput {
  readonly parentID?: SessionSchema.ID
  /** Tasks the Session started and, through their Sessions, every nested task below them. */
  readonly rootID?: SessionSchema.ID
  readonly sessionID?: SessionSchema.ID
  readonly workflowRunID?: string
  readonly teamID?: string
  /** Include finished tasks. Defaults to true. */
  readonly finished?: boolean
  readonly limit?: number
}

export interface Interface {
  readonly notifyStarted: (id: ID) => Effect.Effect<void, NotFoundError>
  readonly create: (input: CreateInput) => Effect.Effect<Info, TransitionError>
  readonly get: (id: ID) => Effect.Effect<Info, NotFoundError>
  readonly list: (input: ListInput) => Effect.Effect<Info[]>
  /** Marks the task running in a Session. A dependent task still blocked by unfinished work cannot start. */
  readonly start: (
    id: ID,
    input: { readonly sessionID?: SessionSchema.ID; readonly owner?: string },
  ) => Effect.Effect<Info, NotFoundError | TransitionError>
  /** Takes a ready task for a participant, like a teammate picking it off the shared list. */
  readonly claim: (
    id: ID,
    owner: string,
    sessionID?: SessionSchema.ID,
  ) => Effect.Effect<Info, NotFoundError | TransitionError>
  readonly assign: (id: ID, owner: string) => Effect.Effect<Info, NotFoundError | TransitionError>
  readonly waiting: (id: ID, waiting: boolean) => Effect.Effect<Info, NotFoundError>
  readonly patch: (
    id: ID,
    input: { readonly sessionID?: SessionSchema.ID; readonly worktree?: Task.Worktree; readonly model?: string },
  ) => Effect.Effect<Info, NotFoundError>
  /** Completes the task. A blocking `TaskCompleted` hook fails it instead, with the hook's reason. */
  readonly complete: (id: ID, result: string) => Effect.Effect<Info, NotFoundError | TransitionError>
  readonly fail: (
    id: ID,
    input: { readonly error: string; readonly status?: "failed" | "cancelled" | "timed_out" },
  ) => Effect.Effect<Info, NotFoundError>
  /** Runs a finished or interrupted task again, keeping its Session so the work continues where it stopped. */
  readonly reopen: (id: ID, input?: { readonly sessionID?: SessionSchema.ID }) => Effect.Effect<Info, NotFoundError>
  /** Settles an exact task generation, or the newest unfinished task for legacy callers. Undefined when none does. */
  readonly settle: (
    sessionID: SessionSchema.ID,
    input: {
      readonly status: "completed" | "error" | "cancelled" | "timed_out"
      readonly output?: string
      readonly error?: string
      readonly taskID?: ID
    },
  ) => Effect.Effect<Info | undefined>
  /** Resolves once the task is finished, or with its current state when the timeout passes first. */
  readonly wait: (id: ID, timeout?: Duration.Input) => Effect.Effect<Info, NotFoundError>
  /** Marks running tasks of a process that stopped as failed, so nothing claims to run after a restart. */
  readonly recover: (predicate: (task: Info) => boolean, error: string) => Effect.Effect<Info[]>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Task") {}

type Row = typeof TaskTable.$inferSelect

export function fromRow(row: Row): Info {
  return {
    id: row.id,
    title: row.title,
    ...(row.description ? { description: row.description } : {}),
    parentID: row.parent_id,
    ...(row.session_id ? { sessionID: row.session_id } : {}),
    ...(row.owner ? { owner: row.owner } : {}),
    status: row.status,
    dependencies: row.dependencies,
    ...(row.agent ? { agent: row.agent } : {}),
    ...(row.model ? { model: row.model } : {}),
    background: row.background,
    ...(row.isolation ? { isolation: row.isolation } : {}),
    ...(row.worktree ? { worktree: row.worktree } : {}),
    ...(row.workflow_run_id && row.workflow_step_id
      ? { workflow: { runID: row.workflow_run_id, stepID: row.workflow_step_id } }
      : {}),
    ...(row.team_id ? { teamID: row.team_id } : {}),
    ...(row.result !== null ? { result: row.result } : {}),
    ...(row.error !== null ? { error: row.error } : {}),
    time: {
      created: row.time_created,
      updated: row.time_updated,
      ...(row.time_started !== null ? { started: row.time_started } : {}),
      ...(row.time_completed !== null ? { completed: row.time_completed } : {}),
    },
  }
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const database = yield* Database.Service
    const db = database.db
    const bus = yield* Bus.Service
    const hooks = yield* LifecycleHooks.Service
    const waiters = new Map<ID, Set<Deferred.Deferred<Info>>>()

    const read = Effect.fnUntraced(function* (id: ID) {
      const row = yield* db.select().from(TaskTable).where(eq(TaskTable.id, id)).get().pipe(Effect.orDie)
      if (!row) return yield* new NotFoundError({ id })
      return fromRow(row)
    })

    const write = Effect.fnUntraced(function* (id: ID, values: Partial<typeof TaskTable.$inferInsert>) {
      yield* db
        .update(TaskTable)
        .set({ ...values, time_updated: Date.now() })
        .where(eq(TaskTable.id, id))
        .run()
        .pipe(Effect.orDie)
      const task = yield* read(id)
      yield* bus.publish(Task.Event.Updated, { task })
      return task
    })

    const unfinished = Effect.fnUntraced(function* (dependencies: readonly ID[]) {
      if (dependencies.length === 0) return []
      const rows = yield* db
        .select({ id: TaskTable.id, status: TaskTable.status })
        .from(TaskTable)
        .where(inArray(TaskTable.id, [...dependencies]))
        .all()
        .pipe(Effect.orDie)
      const done = new Set(rows.filter((row) => row.status === "completed").map((row) => row.id))
      return dependencies.filter((id) => !done.has(id))
    })

    // A finished dependency may make blocked dependents ready; a failed one leaves them blocked with the reason.
    const settleDependents = Effect.fnUntraced(function* (task: Info) {
      const scope = task.teamID
        ? eq(TaskTable.team_id, task.teamID)
        : task.workflow
          ? eq(TaskTable.workflow_run_id, task.workflow.runID)
          : eq(TaskTable.parent_id, task.parentID)
      const blocked = yield* db
        .select()
        .from(TaskTable)
        .where(and(scope, eq(TaskTable.status, "blocked")))
        .all()
        .pipe(Effect.orDie)
      for (const row of blocked.filter((row) => row.dependencies.includes(task.id))) {
        if (task.status !== "completed") {
          yield* write(row.id, { error: `Dependency ${task.id} (${task.title}) ended as ${task.status}` })
          continue
        }
        if ((yield* unfinished(row.dependencies)).length === 0) yield* write(row.id, { status: "ready", error: null })
      }
    })

    const create: Interface["create"] = Effect.fn("Task.create")(function* (input) {
      const id = Task.ID.create()
      const gate = yield* hooks.forSession(input.parentID, {
        event: "TaskCreated",
        match: input.agent,
        payload: { task: { id, title: input.title, description: input.description, agent: input.agent } },
      })
      if (gate.blocked) return yield* new TransitionError({ id, message: gate.reason ?? "Blocked by TaskCreated hook" })
      const dependencies = [...(input.dependencies ?? [])]
      const pending = yield* unfinished(dependencies)
      const now = Date.now()
      yield* db
        .insert(TaskTable)
        .values({
          id,
          parent_id: input.parentID,
          session_id: input.sessionID ?? null,
          owner: input.owner ?? null,
          title: input.title,
          description: input.description ?? null,
          status: pending.length > 0 ? "blocked" : input.running ? "running" : "ready",
          dependencies,
          agent: input.agent ?? null,
          model: input.model ?? null,
          background: input.background ?? false,
          isolation: input.isolation ?? null,
          workflow_run_id: input.workflow?.runID ?? null,
          workflow_step_id: input.workflow?.stepID ?? null,
          team_id: input.teamID ?? null,
          time_created: now,
          time_updated: now,
          time_started: input.running && pending.length === 0 ? now : null,
        })
        .run()
        .pipe(Effect.orDie)
      const task = yield* read(id).pipe(Effect.orDie)
      yield* bus.publish(Task.Event.Updated, { task })
      if (task.status === "running" && !input.deferStarted) yield* started(task)
      return task
    })

    const started = (task: Info) =>
      hooks
        .forSession(task.parentID, {
          event: "TaskStarted",
          match: task.agent,
          payload: { task },
        })
        .pipe(Effect.asVoid)

    const start: Interface["start"] = Effect.fn("Task.start")(function* (id, input) {
      const task = yield* read(id)
      if (Task.terminal(task.status))
        return yield* new TransitionError({ id, message: `Task is already ${task.status}` })
      const pending = yield* unfinished(task.dependencies)
      if (pending.length > 0)
        return yield* new TransitionError({ id, message: `Task is blocked by ${pending.join(", ")}` })
      const next = yield* write(id, {
        status: "running",
        ...(input.sessionID ? { session_id: input.sessionID } : {}),
        ...(input.owner ? { owner: input.owner } : {}),
        time_started: task.time.started ?? Date.now(),
        error: null,
      })
      if (task.status !== "running") yield* started(next)
      return next
    })

    const claim: Interface["claim"] = Effect.fn("Task.claim")(function* (id, owner, sessionID) {
      const task = yield* read(id)
      if (task.owner !== undefined && task.owner !== owner)
        return yield* new TransitionError({ id, message: `Task is already claimed by ${task.owner}` })
      if (task.status !== "ready" && task.status !== "pending" && !(task.status === "running" && task.owner === owner))
        return yield* new TransitionError({ id, message: `Task is ${task.status} and cannot be claimed` })
      return yield* start(id, { owner, ...(sessionID ? { sessionID } : {}) })
    })

    const assign: Interface["assign"] = Effect.fn("Task.assign")(function* (id, owner) {
      const task = yield* read(id)
      if (Task.terminal(task.status))
        return yield* new TransitionError({ id, message: `Task is already ${task.status}` })
      return yield* write(id, { owner })
    })

    const waiting: Interface["waiting"] = Effect.fn("Task.waiting")(function* (id, value) {
      const task = yield* read(id)
      if (value && task.status === "running") return yield* write(id, { status: "waiting" })
      if (!value && task.status === "waiting") return yield* write(id, { status: "running" })
      return task
    })

    const patch: Interface["patch"] = Effect.fn("Task.patch")(function* (id, input) {
      yield* read(id)
      return yield* write(id, {
        ...(input.sessionID ? { session_id: input.sessionID } : {}),
        ...(input.worktree ? { worktree: input.worktree } : {}),
        ...(input.model ? { model: input.model } : {}),
      })
    })

    const finish = Effect.fnUntraced(function* (
      id: ID,
      status: "completed" | "failed" | "cancelled" | "timed_out",
      values: { result?: string; error?: string },
    ) {
      const next = yield* write(id, {
        status,
        result: values.result ?? null,
        error: values.error ?? null,
        time_completed: Date.now(),
      })
      for (const waiter of waiters.get(id) ?? []) yield* Deferred.succeed(waiter, next)
      waiters.delete(id)
      yield* settleDependents(next)
      if (status !== "completed")
        yield* hooks
          .forSession(next.parentID, { event: "TaskFailed", match: next.agent, payload: { task: next } })
          .pipe(Effect.asVoid)
      return next
    })

    const complete: Interface["complete"] = Effect.fn("Task.complete")(function* (id, result) {
      const task = yield* read(id)
      if (Task.terminal(task.status)) return task
      const gate = yield* hooks.forSession(task.parentID, {
        event: "TaskCompleted",
        match: task.agent,
        payload: { task: { ...task, result } },
      })
      if (gate.blocked)
        return yield* finish(id, "failed", {
          result,
          error: `TaskCompleted hook rejected the result: ${gate.reason ?? "no reason given"}`,
        })
      return yield* finish(id, "completed", { result })
    })

    const fail: Interface["fail"] = Effect.fn("Task.fail")(function* (id, input) {
      const task = yield* read(id)
      if (Task.terminal(task.status)) return task
      return yield* finish(id, input.status ?? "failed", { error: input.error })
    })

    const reopen: Interface["reopen"] = Effect.fn("Task.reopen")(function* (id, input) {
      yield* read(id)
      const next = yield* write(id, {
        status: "running",
        ...(input?.sessionID ? { session_id: input.sessionID } : {}),
        result: null,
        error: null,
        time_started: Date.now(),
        time_completed: null,
      })
      yield* started(next)
      return next
    })

    const settle: Interface["settle"] = Effect.fn("Task.settle")(function* (sessionID, input) {
      const row = yield* db
        .select()
        .from(TaskTable)
        .where(
          and(
            eq(TaskTable.session_id, sessionID),
            input.taskID === undefined ? undefined : eq(TaskTable.id, input.taskID),
            inArray(TaskTable.status, ["pending", "blocked", "ready", "running", "waiting"]),
          ),
        )
        .orderBy(desc(TaskTable.time_created))
        .get()
        .pipe(Effect.orDie)
      if (!row) return undefined
      if (input.status === "completed")
        return yield* complete(row.id, input.output ?? "").pipe(
          Effect.catchTag("Task.TransitionError", () => read(row.id)),
          Effect.orDie,
        )
      return yield* fail(row.id, {
        error: input.error ?? (input.status === "cancelled" ? "Cancelled" : "Failed"),
        status: input.status === "error" ? "failed" : input.status,
      }).pipe(Effect.orDie)
    })

    const family = Effect.fnUntraced(function* (rootID: SessionSchema.ID) {
      const ids = new Set([rootID])
      let frontier = [rootID]
      while (frontier.length) {
        const rows = yield* db
          .select({ id: TaskTable.session_id })
          .from(TaskTable)
          .where(and(inArray(TaskTable.parent_id, frontier), isNotNull(TaskTable.session_id)))
          .all()
          .pipe(Effect.orDie)
        frontier = rows.flatMap((row) => (row.id && !ids.has(row.id) ? [row.id] : []))
        for (const id of frontier) ids.add(id)
      }
      return [...ids]
    })

    const list: Interface["list"] = Effect.fn("Task.list")(function* (input) {
      const filters = [
        input.parentID ? eq(TaskTable.parent_id, input.parentID) : undefined,
        input.rootID ? inArray(TaskTable.parent_id, yield* family(input.rootID)) : undefined,
        input.sessionID ? eq(TaskTable.session_id, input.sessionID) : undefined,
        input.workflowRunID ? eq(TaskTable.workflow_run_id, input.workflowRunID) : undefined,
        input.teamID ? eq(TaskTable.team_id, input.teamID) : undefined,
        input.finished === false
          ? or(
              inArray(TaskTable.status, ["pending", "blocked", "ready", "running", "waiting"]),
              isNull(TaskTable.time_completed),
            )
          : undefined,
      ].filter((filter) => filter !== undefined)
      const rows = yield* db
        .select()
        .from(TaskTable)
        .where(filters.length ? and(...filters) : undefined)
        .orderBy(desc(TaskTable.time_created), desc(TaskTable.id))
        .limit(input.limit ?? 200)
        .all()
        .pipe(Effect.orDie)
      return rows.map(fromRow).reverse()
    })

    const wait: Interface["wait"] = Effect.fn("Task.wait")(function* (id, timeout) {
      const done = yield* Deferred.make<Info>()
      const set = waiters.get(id) ?? new Set()
      set.add(done)
      waiters.set(id, set)
      const current = yield* read(id).pipe(Effect.tapError(() => Effect.sync(() => set.delete(done))))
      if (Task.terminal(current.status)) {
        set.delete(done)
        return current
      }
      const settled = yield* (
        timeout === undefined
          ? Deferred.await(done)
          : Deferred.await(done).pipe(
              Effect.timeoutOption(timeout),
              Effect.map((x) => (x._tag === "Some" ? x.value : undefined)),
            )
      ).pipe(Effect.ensuring(Effect.sync(() => set.delete(done))))
      return settled ?? (yield* read(id))
    })

    const recover: Interface["recover"] = Effect.fn("Task.recover")(function* (predicate, error) {
      const rows = yield* db
        .select()
        .from(TaskTable)
        .where(inArray(TaskTable.status, ["running", "waiting"]))
        .all()
        .pipe(Effect.orDie)
      const stale = rows.map(fromRow).filter(predicate)
      return yield* Effect.forEach(stale, (task) => finish(task.id, "failed", { error })).pipe(Effect.orDie)
    })

    return Service.of({
      create,
      get: Effect.fn("Task.get")((id) => read(id)),
      list,
      start,
      claim,
      assign,
      waiting,
      patch,
      complete,
      fail,
      reopen,
      settle,
      wait,
      recover,
      notifyStarted: (id) => read(id).pipe(Effect.flatMap(started)),
    })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [Database.node, Bus.node, LifecycleHooks.node],
})
