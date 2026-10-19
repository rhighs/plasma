import { describe, expect } from "bun:test"
import fs from "fs/promises"
import path from "path"
import { eq } from "drizzle-orm"
import { Context, Effect, Layer } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { AbsolutePath } from "@supercode/core/schema"
import { Git } from "@supercode/core/git"
import { Database } from "@supercode/core/database/database"
import { Bus } from "@supercode/core/bus"
import { Project } from "@supercode/core/project"
import { ProjectTable } from "@supercode/core/project/sql"
import { RepoSet } from "@supercode/core/repo-set"
import { Worktree } from "@supercode/core/worktree"
import { WorktreeStrategies } from "@supercode/core/worktree/strategies"
import { WorktreeTable } from "@supercode/core/worktree/sql"
import { Location } from "@supercode/core/location"
import { Global } from "@supercode/util/global"
import { FSUtil } from "@supercode/util/fs-util"
import { Config } from "@supercode/core/config"
import { initRepo } from "./fixture/git"
import { tmpdir } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const infrastructure = AppNodeBuilder.build(LayerNode.group([Project.node, Database.node, Bus.node]))

const it = testEffect(
  Layer.unwrap(
    Effect.gen(function* () {
      const database = yield* Database.Service
      const bus = yield* Bus.Service
      const root = yield* Effect.acquireRelease(
        Effect.promise(() => tmpdir()),
        (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
      )
      const data = yield* Effect.promise(() => fs.realpath(root.path))
      return Layer.mergeAll(Config.testLayer(), repoSetLayer(database, bus, data), Layer.succeed(Data, data))
    }),
  ).pipe(Layer.provideMerge(infrastructure)),
)

class Data extends Context.Service<Data, string>()("RepoSetTestData") {}

function repoSetLayer(database: Database.Interface, bus: Bus.Interface, data: string) {
  return AppNodeBuilder.build(
    LayerNode.group([
      RepoSet.node,
      Worktree.node,
      WorktreeStrategies.node,
      Git.node,
      FSUtil.node,
      Location.node,
      Global.node,
    ]),
    [
      Database.node.replace(Layer.succeed(Database.Service, database)),
      Bus.node.replace(Layer.succeed(Bus.Service, bus)),
      Global.node.replace(Global.layerWith({ data })),
      Location.node.replace(
        Layer.succeed(
          Location.Service,
          Location.Service.of({
            directory: AbsolutePath.make(data),
            project: {
              id: Project.ID.make("repo-set-host"),
              directory: AbsolutePath.make(data),
              canonical: AbsolutePath.make(data),
            },
          }),
        ),
      ),
    ],
  ).pipe(Layer.fresh)
}

const repo = Effect.fnUntraced(function* (name: string) {
  const dir = yield* Effect.acquireRelease(
    Effect.promise(() => tmpdir()),
    (d) => Effect.promise(() => d[Symbol.asyncDispose]()),
  )
  yield* Effect.promise(() => initRepo(dir.path))
  const directory = AbsolutePath.make(yield* Effect.promise(() => fs.realpath(dir.path)))
  const projectID = Project.ID.make(name)
  const { db } = yield* Database.Service
  yield* db
    .insert(ProjectTable)
    .values({ id: projectID, worktree: directory, sandboxes: [], time_created: 1, time_updated: 1 })
    .run()
    .pipe(Effect.orDie)
  yield* db.insert(WorktreeTable).values({ project_id: projectID, directory }).run().pipe(Effect.orDie)
  return { projectID, directory }
})

describe("RepoSet", () => {
  it.live("saves sets, rejects duplicate and unknown members", () =>
    Effect.gen(function* () {
      const a = yield* repo("set-a")
      const sets = yield* RepoSet.Service

      const made = yield* sets.create({ name: "pair", members: [{ projectID: a.projectID, branch: "main" }] })
      expect((yield* sets.list()).map((s) => s.id)).toContain(made.id)

      const dup = yield* sets
        .create({ name: "dup", members: [{ projectID: a.projectID }, { projectID: a.projectID }] })
        .pipe(Effect.flip)
      expect(dup).toBeInstanceOf(RepoSet.InvalidMembersError)

      const unknown = yield* sets
        .create({ name: "ghost", members: [{ projectID: Project.ID.make("not-a-project") }] })
        .pipe(Effect.flip)
      expect(unknown).toBeInstanceOf(Project.NotFoundError)

      yield* sets.remove(made.id)
      expect((yield* sets.list()).map((s) => s.id)).not.toContain(made.id)
      expect(yield* sets.remove(made.id).pipe(Effect.flip)).toBeInstanceOf(RepoSet.NotFoundError)
    }),
  )

  it.live("starts one worktree per member and keeps tasks across a service restart", () =>
    Effect.gen(function* () {
      const a = yield* repo("start-a")
      const b = yield* repo("start-b")
      const data = yield* Data
      const sets = yield* RepoSet.Service
      const made = yield* sets.create({
        name: "pair",
        members: [{ projectID: a.projectID }, { projectID: b.projectID }],
      })

      const task = yield* sets.start({ setID: made.id, name: "feature" })

      expect(task.members.map((m) => m.projectID)).toEqual([a.projectID, b.projectID])
      for (const m of task.members) {
        expect(m.directory.startsWith(data)).toBe(true)
        expect(yield* Effect.promise(() => fs.stat(path.join(m.directory, ".git")).then(() => true))).toBe(true)
      }
      expect(new Set(task.members.map((m) => m.directory)).size).toBe(2)

      const database = yield* Database.Service
      const bus = yield* Bus.Service
      const context = yield* Layer.build(repoSetLayer(database, bus, data))
      const restarted = Context.get(context, RepoSet.Service)
      expect((yield* restarted.tasks()).find((t) => t.id === task.id)).toEqual(task)

      yield* restarted.removeTask(task.id)
      expect((yield* sets.tasks()).map((t) => t.id)).not.toContain(task.id)
      expect(yield* sets.removeTask(task.id).pipe(Effect.flip)).toBeInstanceOf(RepoSet.TaskNotFoundError)
      for (const m of task.members)
        expect(yield* Effect.promise(() => fs.stat(m.directory).then(() => true))).toBe(true)
    }),
  )

  it.live("rolls back created worktrees when a later member fails", () =>
    Effect.gen(function* () {
      const a = yield* repo("rollback-a")
      const b = yield* repo("rollback-b")
      const sets = yield* RepoSet.Service
      const worktrees = yield* Worktree.Service
      const made = yield* sets.create({
        name: "pair",
        members: [{ projectID: a.projectID }, { projectID: b.projectID }],
      })
      yield* Effect.promise(() => fs.rm(b.directory, { recursive: true, force: true }))
      const before = yield* worktrees.list({ projectID: a.projectID })
      const tasks = yield* sets.tasks()

      const err = yield* sets.start({ setID: made.id, name: "doomed" }).pipe(Effect.flip)

      expect(err).toBeInstanceOf(RepoSet.StartError)
      if (!(err instanceof RepoSet.StartError)) return
      expect(err.projectID).toBe(b.projectID)
      expect(err.rolledBack).toHaveLength(1)
      expect(err.rollbackFailed).toEqual([])
      expect(
        yield* Effect.promise(() =>
          fs.stat(err.rolledBack[0]).then(
            () => true,
            () => false,
          ),
        ),
      ).toBe(false)
      expect(yield* worktrees.list({ projectID: a.projectID })).toEqual(before)
      expect(yield* sets.tasks()).toEqual(tasks)
    }),
  )

  it.live("skips setup unless approved and rolls back a member whose setup fails", () =>
    Effect.gen(function* () {
      const a = yield* repo("setup-a")
      const b = yield* repo("setup-b")
      const sets = yield* RepoSet.Service
      const worktrees = yield* Worktree.Service
      const { db } = yield* Database.Service
      yield* db
        .update(ProjectTable)
        .set({ commands: { start: "bun -e \"await Bun.write('ran.txt', '1')\"" } })
        .where(eq(ProjectTable.id, a.projectID))
        .run()
        .pipe(Effect.orDie)
      yield* db
        .update(ProjectTable)
        .set({ commands: { start: "exit 7" } })
        .where(eq(ProjectTable.id, b.projectID))
        .run()
        .pipe(Effect.orDie)
      const made = yield* sets.create({
        name: "pair",
        members: [{ projectID: a.projectID }, { projectID: b.projectID }],
      })
      const exists = (file: string) =>
        Effect.promise(() =>
          fs.stat(file).then(
            () => true,
            () => false,
          ),
        )

      const skipped = yield* sets.start({ setID: made.id, name: "plain" })
      for (const m of skipped.members) expect(yield* exists(path.join(m.directory, "ran.txt"))).toBe(false)

      const before = yield* worktrees.list({ projectID: a.projectID })
      const beforeB = yield* worktrees.list({ projectID: b.projectID })
      const err = yield* sets.start({ setID: made.id, name: "approved", setup: true }).pipe(Effect.flip)

      expect(err).toBeInstanceOf(RepoSet.StartError)
      if (!(err instanceof RepoSet.StartError)) return
      expect(err.projectID).toBe(b.projectID)
      expect(err.rollbackFailed).toEqual([])
      expect(yield* worktrees.list({ projectID: a.projectID })).toEqual(before)
      expect(yield* worktrees.list({ projectID: b.projectID })).toEqual(beforeB)
      const root = path.dirname(skipped.members[0].directory)
      expect(yield* exists(path.join(root, "approved"))).toBe(false)
    }),
  )

  it.live("starts concurrent tasks from one set in separate directories", () =>
    Effect.gen(function* () {
      const a = yield* repo("conc-a")
      const b = yield* repo("conc-b")
      const sets = yield* RepoSet.Service
      const made = yield* sets.create({
        name: "pair",
        members: [{ projectID: a.projectID }, { projectID: b.projectID }],
      })

      const [one, two] = yield* Effect.all([sets.start({ setID: made.id }), sets.start({ setID: made.id })], {
        concurrency: "unbounded",
      })

      const dirs = [...one.members, ...two.members].map((m) => m.directory)
      expect(new Set(dirs).size).toBe(4)
      expect(one.id).not.toBe(two.id)
    }),
  )

  it.live("reports unknown sets", () =>
    Effect.gen(function* () {
      const sets = yield* RepoSet.Service
      const err = yield* sets.start({ setID: RepoSet.ID.make("missing") }).pipe(Effect.flip)
      expect(err).toBeInstanceOf(RepoSet.NotFoundError)
    }),
  )
})
