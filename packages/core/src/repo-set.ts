export * as RepoSet from "./repo-set.js"

import { RepoSet } from "@supercode/schema/repo-set"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { desc, eq, inArray } from "drizzle-orm"
import { Context, Effect, Layer, Schema } from "effect"
import { Database } from "./database/database.js"
import { Project } from "./project.js"
import { ProjectTable } from "./project/sql.js"
import { RepoSetTable, RepoTaskTable } from "./repo-set/sql.js"
import { Worktree } from "./worktree.js"

export const ID = RepoSet.ID
export const TaskID = RepoSet.TaskID
export const Info = RepoSet.Info
export const Task = RepoSet.Task
export const CreateInput = RepoSet.CreateInput
export const StartInput = RepoSet.StartInput

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("RepoSet.NotFoundError", {
  setID: RepoSet.ID,
}) {}

export class TaskNotFoundError extends Schema.TaggedError<TaskNotFoundError>()("RepoSet.TaskNotFoundError", {
  taskID: RepoSet.TaskID,
}) {}

export class InvalidMembersError extends Schema.TaggedError<InvalidMembersError>()("RepoSet.InvalidMembersError", {
  message: Schema.String,
}) {}

export class StartError extends Schema.TaggedError<StartError>()("RepoSet.StartError", {
  projectID: Project.ID,
  message: Schema.String,
  rolledBack: Schema.Array(Schema.String),
  rollbackFailed: Schema.Array(Schema.String),
}) {}

export interface Interface {
  readonly list: () => Effect.Effect<RepoSet.Info[]>
  readonly create: (
    input: RepoSet.CreateInput,
  ) => Effect.Effect<RepoSet.Info, InvalidMembersError | Project.NotFoundError>
  readonly remove: (setID: RepoSet.ID) => Effect.Effect<void, NotFoundError>
  readonly start: (
    input: RepoSet.StartInput,
  ) => Effect.Effect<RepoSet.Task, NotFoundError | Project.NotFoundError | StartError>
  readonly tasks: () => Effect.Effect<RepoSet.Task[]>
  readonly removeTask: (taskID: RepoSet.TaskID) => Effect.Effect<void, TaskNotFoundError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/RepoSet") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    const worktrees = yield* Worktree.Service

    const info = (row: typeof RepoSetTable.$inferSelect): RepoSet.Info => ({
      id: row.id,
      name: row.name,
      members: row.members,
      timeCreated: row.time_created,
    })

    const task = (row: typeof RepoTaskTable.$inferSelect): RepoSet.Task => ({
      id: row.id,
      setID: row.set_id,
      name: row.name,
      members: row.members,
      timeCreated: row.time_created,
    })

    const requireProjects = Effect.fnUntraced(function* (ids: ReadonlyArray<Project.ID>) {
      const unique = [...new Set(ids)]
      const rows = yield* db
        .select({ id: ProjectTable.id })
        .from(ProjectTable)
        .where(inArray(ProjectTable.id, unique))
        .all()
        .pipe(Effect.orDie)
      const known = new Set(rows.map((row) => row.id))
      const missing = unique.find((id) => !known.has(id))
      if (missing) return yield* new Project.NotFoundError({ projectID: missing })
    })

    const rollback = Effect.fnUntraced(function* (created: ReadonlyArray<RepoSet.TaskMember>) {
      const failed: string[] = []
      const done: string[] = []
      for (const member of created.toReversed()) {
        const removed = yield* worktrees
          .remove({ projectID: member.projectID, directory: member.directory, force: true })
          .pipe(Effect.exit)
        if (removed._tag === "Success") done.push(member.directory)
        else failed.push(member.directory)
      }
      return { done, failed }
    })

    return Service.of({
      list: Effect.fn("RepoSet.list")(function* () {
        const rows = yield* db
          .select()
          .from(RepoSetTable)
          .orderBy(desc(RepoSetTable.time_created))
          .all()
          .pipe(Effect.orDie)
        return rows.map(info)
      }),
      create: Effect.fn("RepoSet.create")(function* (input) {
        const ids = input.members.map((member) => member.projectID)
        if (new Set(ids).size !== ids.length)
          return yield* new InvalidMembersError({ message: "A repository can appear only once in a set" })
        yield* requireProjects(ids)
        const row = yield* db
          .insert(RepoSetTable)
          .values({
            id: RepoSet.ID.make(crypto.randomUUID()),
            name: input.name,
            members: [...input.members],
          })
          .returning()
          .get()
          .pipe(Effect.orDie)
        return info(row)
      }),
      remove: Effect.fn("RepoSet.remove")(function* (setID) {
        const row = yield* db
          .delete(RepoSetTable)
          .where(eq(RepoSetTable.id, setID))
          .returning({ id: RepoSetTable.id })
          .get()
          .pipe(Effect.orDie)
        if (!row) return yield* new NotFoundError({ setID })
      }),
      start: Effect.fn("RepoSet.start")(function* (input) {
        const row = yield* db
          .select()
          .from(RepoSetTable)
          .where(eq(RepoSetTable.id, input.setID))
          .get()
          .pipe(Effect.orDie)
        if (!row) return yield* new NotFoundError({ setID: input.setID })
        yield* requireProjects(row.members.map((member) => member.projectID))
        const created: RepoSet.TaskMember[] = []
        const failure = yield* Effect.forEach(row.members, (member) =>
          worktrees
            .create({
              projectID: member.projectID,
              branch: member.branch,
              name: input.name,
              setup: input.setup === true,
            })
            .pipe(
              Effect.tap((made) => Effect.sync(() => created.push({ ...member, directory: made.directory }))),
              Effect.mapError((err) => ({ member, message: err.message })),
            ),
        ).pipe(Effect.flip, Effect.option)
        if (failure._tag === "Some") {
          const undone = yield* rollback(created)
          return yield* new StartError({
            projectID: failure.value.member.projectID,
            message: failure.value.message,
            rolledBack: undone.done,
            rollbackFailed: undone.failed,
          })
        }
        const saved = yield* db
          .insert(RepoTaskTable)
          .values({
            id: RepoSet.TaskID.make(crypto.randomUUID()),
            set_id: row.id,
            name: input.name ?? row.name,
            members: created,
          })
          .returning()
          .get()
          .pipe(Effect.orDie)
        return task(saved)
      }),
      tasks: Effect.fn("RepoSet.tasks")(function* () {
        const rows = yield* db
          .select()
          .from(RepoTaskTable)
          .orderBy(desc(RepoTaskTable.time_created))
          .all()
          .pipe(Effect.orDie)
        return rows.map(task)
      }),
      removeTask: Effect.fn("RepoSet.removeTask")(function* (taskID) {
        const row = yield* db
          .delete(RepoTaskTable)
          .where(eq(RepoTaskTable.id, taskID))
          .returning({ id: RepoTaskTable.id })
          .get()
          .pipe(Effect.orDie)
        if (!row) return yield* new TaskNotFoundError({ taskID })
      }),
    })
  }),
)

export const node = makeGlobalNode({ service: Service, layer, deps: [Database.node, Worktree.node] })
