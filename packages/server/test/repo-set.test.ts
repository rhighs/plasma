import { $ } from "bun"
import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { startServer } from "./fixture/server"
import { Supercode } from "@supercode/client"
import { initRepo } from "../../core/test/fixture/git"

it.live("repository sets start a multi-repo task over HTTP and roll back partial failures", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-repo-set-")))
    const first = path.join(tmp.path, "first")
    const second = path.join(tmp.path, "second")
    yield* Effect.promise(async () => {
      await fs.mkdir(first)
      await fs.mkdir(second)
      await initRepo(first)
      await initRepo(second)
      await $`git commit --amend --allow-empty -m second`.cwd(second).quiet()
    })
    const server = yield* startServer(path.join(tmp.path, "config"))
    const api = Supercode.make({ baseUrl: server.base, headers: server.headers })
    yield* Effect.promise(async () => {
      const a = (await api.session.create({ location: { directory: first } })).projectID
      const b = (await api.session.create({ location: { directory: second } })).projectID

      await expect(
        api.repoSet.create({ name: "dup", members: [{ projectID: a }, { projectID: a }] }),
      ).rejects.toMatchObject({ _tag: "InvalidRequestError" })
      await expect(api.repoSet.create({ name: "ghost", members: [{ projectID: "unknown" }] })).rejects.toMatchObject({
        _tag: "ProjectNotFoundError",
      })

      const set = await api.repoSet.create({ name: "pair", members: [{ projectID: a }, { projectID: b }] })
      expect(await api.repoSet.list()).toEqual([set])

      const task = await api.repoSet.start({ setID: set.id, name: "feature" })
      expect(task.members.map((m) => m.projectID)).toEqual([a, b])
      expect(await api.repoSet.task.list()).toEqual([task])
      for (const m of task.members)
        expect((await api.worktree.list({ projectID: m.projectID })).map((w) => w.directory)).toContain(m.directory)

      await api.repoSet.task.remove({ taskID: task.id })
      expect(await api.repoSet.task.list()).toEqual([])
      await expect(api.repoSet.task.remove({ taskID: task.id })).rejects.toMatchObject({ _tag: "RepoSetNotFoundError" })

      await fs.rm(second, { recursive: true })
      const before = await api.worktree.list({ projectID: a })
      await expect(api.repoSet.start({ setID: set.id, name: "doomed" })).rejects.toMatchObject({
        _tag: "RepoSetStartError",
        projectID: b,
        rollbackFailed: [],
      })
      expect(await api.worktree.list({ projectID: a })).toEqual(before)
      expect(await api.repoSet.task.list()).toEqual([])

      await api.repoSet.remove({ setID: set.id })
      await expect(api.repoSet.start({ setID: set.id })).rejects.toMatchObject({ _tag: "RepoSetNotFoundError" })
    })
  }),
)
