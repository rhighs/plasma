import { $ } from "bun"
import { describe, expect } from "bun:test"
import fs from "fs/promises"
import path from "path"
import { Deferred, Effect, Fiber, Layer } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Git } from "@supercode/core/git"
import { Global } from "@supercode/util/global"
import { Location } from "@supercode/core/location"
import { AbsolutePath, RelativePath } from "@supercode/core/schema"
import { Snapshot } from "@supercode/core/snapshot"
import { Hash } from "@supercode/util/hash"
import { tmpdir } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

describe("Snapshot", () => {
  testEffect(Layer.empty).live("keeps lazy repository discovery after the first caller is interrupted", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          const project = path.join(tmp.path, "project")
          yield* Effect.promise(async () => {
            await fs.mkdir(project)
            await fs.writeFile(path.join(project, "tracked.txt"), "one\n")
            await initGit(project)
          })

          const git = yield* Git.Service.pipe(Effect.provide(AppNodeBuilder.build(Git.node)))
          const location = yield* Location.Service.pipe(
            Effect.provide(
              AppNodeBuilder.build(Location.boundNode(Location.Ref.make({ directory: AbsolutePath.make(project) }))),
            ),
          )
          const started = yield* Deferred.make<void>()
          const release = yield* Deferred.make<void>()
          let discoveries = 0
          let creations = 0
          const instrumented = Git.Service.of({
            ...git,
            repo: {
              ...git.repo,
              discover: (input) => {
                discoveries++
                return git.repo.discover(input)
              },
              create: (input) =>
                Effect.gen(function* () {
                  creations++
                  yield* Deferred.succeed(started, undefined)
                  yield* Deferred.await(release)
                  return yield* git.repo.create(input)
                }),
            },
          })
          const layer = AppNodeBuilder.build(Snapshot.node, [
            Location.node.replace(Layer.succeed(Location.Service, location)),
            Global.node.replace(Global.layerWith({ data: tmp.path, config: path.join(tmp.path, "config") })),
            Git.node.replace(Layer.succeed(Git.Service, instrumented)),
          ])

          yield* Effect.gen(function* () {
            const snapshot = yield* Snapshot.Service
            expect(discoveries).toBe(0)

            const interrupted = yield* snapshot.capture().pipe(Effect.forkChild)
            yield* Deferred.await(started)
            expect(discoveries).toBe(1)
            expect(creations).toBe(1)
            yield* Fiber.interrupt(interrupted)

            const capture = yield* snapshot.capture().pipe(Effect.forkChild)
            expect(discoveries).toBe(1)
            expect(creations).toBe(1)
            yield* Deferred.succeed(release, undefined)
            expect(yield* Fiber.join(capture)).toBeDefined()
            expect(discoveries).toBe(1)
            expect(creations).toBe(1)
          }).pipe(Effect.provide(layer))
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
    ),
  )

  testEffect(Layer.empty).live("captures and restores Location-scoped changes", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          const project = path.join(tmp.path, "project")
          const location = path.join(project, "scope")
          yield* Effect.promise(async () => {
            await fs.mkdir(location, { recursive: true })
            await fs.writeFile(path.join(location, "tracked.txt"), "one\n")
            await fs.writeFile(path.join(project, "outside.txt"), "outside\n")
            await initGit(project)
          })

          const layer = snapshotLayer(tmp.path, location)
          yield* Effect.gen(function* () {
            const snapshot = yield* Snapshot.Service
            const before = yield* snapshot.capture()
            expect(before).toBeDefined()
            if (!before) return

            yield* Effect.promise(async () => {
              await fs.writeFile(path.join(location, "tracked.txt"), "two\n")
              await fs.writeFile(path.join(location, "added.txt"), "added\n")
              await fs.writeFile(path.join(project, "outside.txt"), "changed outside\n")
            })
            const after = yield* snapshot.capture()
            expect(after).toBeDefined()
            if (!after) return

            expect(yield* snapshot.files({ from: before, to: after })).toEqual([
              RelativePath.make("scope/added.txt"),
              RelativePath.make("scope/tracked.txt"),
            ])
            const plan = new Map([[RelativePath.make("scope/tracked.txt"), before]])
            yield* snapshot.restore({ files: plan })
            expect(yield* read(path.join(location, "tracked.txt"))).toBe("one\n")
            expect(yield* read(path.join(location, "added.txt"))).toBe("added\n")
            expect(yield* read(path.join(project, "outside.txt"))).toBe("changed outside\n")
          }).pipe(Effect.provide(layer))
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
    ),
  )

  testEffect(Layer.empty).live("applies availability transforms", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          const project = path.join(tmp.path, "project")
          yield* Effect.promise(async () => {
            await fs.mkdir(project)
            await fs.writeFile(path.join(project, "tracked.txt"), "one\n")
            await initGit(project)
          })

          yield* Effect.gen(function* () {
            const snapshot = yield* Snapshot.Service
            const registration = yield* snapshot.transform((editor) => editor.configure(false))
            expect(yield* snapshot.capture()).toBeUndefined()

            yield* registration.dispose
            expect(yield* snapshot.capture()).toBeDefined()
          }).pipe(Effect.provide(snapshotLayer(tmp.path, project)))
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
    ),
  )

  testEffect(Layer.empty).live("treats capture outside Git as unavailable", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          expect(
            yield* Effect.gen(function* () {
              const snapshot = yield* Snapshot.Service
              return yield* snapshot.capture()
            }).pipe(Effect.provide(snapshotLayer(tmp.path, tmp.path))),
          ).toBeUndefined()
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
    ),
  )

  testEffect(Layer.empty).live(
    "maintenance prunes snapshots past retention at most daily and never touches the project repository",
    () =>
      Effect.acquireUseRelease(
        Effect.promise(() => tmpdir()),
        (tmp) =>
          Effect.gen(function* () {
            const project = path.join(tmp.path, "project")
            const file = path.join(project, "tracked.txt")
            const dangling = yield* Effect.promise(async () => {
              await fs.mkdir(project)
              // Sizes differ from the next write because the first capture's seeded index cannot see a
              // same-size edit made within the commit's second.
              await fs.writeFile(file, "initial\n")
              await initGit(project, true)
              await fs.writeFile(path.join(tmp.path, "dangling.txt"), "dangling\n")
              const oid = (
                await $`git hash-object -w ${path.join(tmp.path, "dangling.txt")}`.cwd(project).text()
              ).trim()
              await age(looseObject(path.join(project, ".git"), oid))
              return oid
            })
            const projectObjects = () => Effect.promise(() => listFiles(path.join(project, ".git", "objects")))
            const before = yield* projectObjects()

            yield* Effect.gen(function* () {
              const snapshot = yield* Snapshot.Service
              yield* Effect.promise(() => fs.writeFile(file, "two\n"))
              const old = yield* snapshot.capture()
              if (!old) throw new Error("capture failed")
              const repository = yield* Effect.promise(() => snapshotRepository(tmp.path))
              const oldObjects = yield* Effect.promise(() => listFiles(path.join(repository, "objects")))
              yield* Effect.promise(() => fs.writeFile(file, "three\n"))
              const recent = yield* snapshot.capture()
              if (!recent) throw new Error("capture failed")
              yield* Effect.promise(() =>
                Promise.all(oldObjects.map((object) => age(path.join(repository, "objects", object)))),
              )

              expect(yield* exists(looseObject(repository, old))).toBe(true)
              // Last maintained long ago, even if the background sweep already visited the new repository.
              const stamp = path.join(repository, "supercode-maintenance")
              yield* Effect.promise(() => fs.writeFile(stamp, "0"))
              yield* snapshot.maintain()
              expect(yield* exists(looseObject(repository, old))).toBe(false)
              expect(yield* exists(looseObject(repository, recent))).toBe(true)
              expect(yield* projectObjects()).toEqual(before)
              expect(yield* exists(looseObject(path.join(project, ".git"), dangling))).toBe(true)

              const orphan = yield* Effect.promise(async () => {
                await fs.writeFile(path.join(tmp.path, "orphan.txt"), "orphan\n")
                const oid = (
                  await $`git --git-dir ${repository} hash-object -w ${path.join(tmp.path, "orphan.txt")}`.text()
                ).trim()
                await age(looseObject(repository, oid))
                return oid
              })
              yield* snapshot.maintain()
              expect(yield* exists(looseObject(repository, orphan))).toBe(true)
              yield* Effect.promise(() => fs.writeFile(stamp, "0"))
              yield* snapshot.maintain()
              expect(yield* exists(looseObject(repository, orphan))).toBe(false)
            }).pipe(Effect.provide(snapshotLayer(tmp.path, project)))
          }),
        (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
      ),
    { timeout: 15_000 },
  )

  for (const packed of [false, true])
    testEffect(Layer.empty).live(
      `maintenance keeps a ${packed ? "packed" : "loose"} snapshot recaptured unchanged after it aged`,
      () =>
        Effect.acquireUseRelease(
          Effect.promise(() => tmpdir()),
          (tmp) =>
            Effect.gen(function* () {
              const project = path.join(tmp.path, "project")
              const file = path.join(project, "a.txt")
              yield* Effect.promise(async () => {
                await fs.mkdir(project)
                // Sizes differ from the next write because the first capture's seeded index cannot see a
                // same-size edit made within the commit's second.
                await fs.writeFile(file, "base\n")
                await initGit(project, true)
              })

              yield* Effect.gen(function* () {
                const snapshot = yield* Snapshot.Service
                yield* Effect.promise(() => fs.writeFile(file, "first edit\n"))
                const old = yield* snapshot.capture()
                const repository = yield* Effect.promise(() => snapshotRepository(tmp.path))
                const git = (...args: string[]) => $`git --git-dir ${repository} ${args}`.quiet()
                // The project sat unchanged past retention, possibly after gc packed the index's objects.
                yield* Effect.promise(async () => {
                  if (packed) await git("repack", "-d", "-l", "-q")
                  const objects = await listFiles(path.join(repository, "objects"))
                  await Promise.all(objects.map((object) => age(path.join(repository, "objects", object))))
                })
                const reused = yield* snapshot.capture()
                if (!old || !reused) throw new Error("capture failed")
                expect(reused).toBe(old)
                yield* Effect.promise(() => fs.writeFile(file, "second edit\n"))
                expect(yield* snapshot.capture()).toBeDefined()
                // A second pack past gc.autoPackLimit makes maintenance repack everything and expire old packed objects.
                if (packed)
                  yield* Effect.promise(async () => {
                    await git("repack", "-d", "-l", "-q")
                    await git("config", "gc.autoPackLimit", "1")
                  })
                yield* Effect.promise(() => fs.writeFile(path.join(repository, "supercode-maintenance"), "0"))
                yield* snapshot.maintain()

                yield* snapshot.restore({ files: new Map([[RelativePath.make("a.txt"), reused]]) })
                expect(yield* read(file)).toBe("first edit\n")
              }).pipe(Effect.provide(snapshotLayer(tmp.path, project)))
            }),
          (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
        ),
      { timeout: 15_000 },
    )

  testEffect(Layer.empty).live("reports a pruned snapshot as unavailable without changing any file", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          const project = path.join(tmp.path, "project")
          const write = (a: string, b: string) =>
            Effect.promise(() =>
              Promise.all([fs.writeFile(path.join(project, "a.txt"), a), fs.writeFile(path.join(project, "b.txt"), b)]),
            )
          yield* Effect.promise(async () => {
            await fs.mkdir(project)
            // Sizes differ from the next write because the first capture's seeded index cannot see a
            // same-size edit made within the commit's second.
            await fs.writeFile(path.join(project, "a.txt"), "a\n")
            await fs.writeFile(path.join(project, "b.txt"), "b\n")
            await initGit(project, true)
          })

          yield* Effect.gen(function* () {
            const snapshot = yield* Snapshot.Service
            yield* write("a1\n", "b1\n")
            const pruned = yield* snapshot.capture()
            yield* write("a2\n", "b2\n")
            const kept = yield* snapshot.capture()
            if (!pruned || !kept) throw new Error("capture failed")
            yield* write("a3\n", "b3\n")
            const repository = yield* Effect.promise(() => snapshotRepository(tmp.path))
            yield* Effect.promise(() => fs.rm(looseObject(repository, pruned)))

            const restore = yield* snapshot
              .restore({
                files: new Map([
                  [RelativePath.make("a.txt"), kept],
                  [RelativePath.make("b.txt"), pruned],
                ]),
              })
              .pipe(Effect.flip)
            expect(yield* read(path.join(project, "a.txt"))).toBe("a3\n")
            expect(yield* read(path.join(project, "b.txt"))).toBe("b3\n")
            expect(restore).toMatchObject({ operation: "restore", unavailable: true })
            expect(restore.message).toContain("No files were changed")

            expect(yield* snapshot.diff({ from: pruned, to: kept }).pipe(Effect.flip)).toMatchObject({
              operation: "diff",
              unavailable: true,
            })
            expect(yield* snapshot.files({ from: pruned, to: kept }).pipe(Effect.flip)).toMatchObject({
              operation: "files",
              unavailable: true,
            })

            yield* snapshot.restore({ files: new Map([[RelativePath.make("a.txt"), kept]]) })
            expect(yield* read(path.join(project, "a.txt"))).toBe("a2\n")
          }).pipe(Effect.provide(snapshotLayer(tmp.path, project)))
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
    ),
  )

  testEffect(Layer.empty).live(
    "isolates snapshot indexes by canonical Git worktree",
    () =>
      Effect.acquireUseRelease(
        Effect.promise(() => tmpdir()),
        (tmp) =>
          Effect.gen(function* () {
            const project = path.join(tmp.path, "project")
            const linked = path.join(tmp.path, "linked")
            yield* Effect.promise(async () => {
              await fs.mkdir(project)
              await fs.writeFile(path.join(project, "tracked.txt"), "main\n")
              await initGit(project, true)
              await $`git -c core.fsmonitor=false worktree add --detach ${linked} HEAD`.cwd(project).quiet()
            })

            const capture = (directory: string) =>
              Effect.gen(function* () {
                const snapshot = yield* Snapshot.Service
                return yield* snapshot.capture()
              }).pipe(Effect.provide(snapshotLayer(tmp.path, directory)))
            expect(yield* capture(project)).toBeDefined()
            expect(yield* capture(linked)).toBeDefined()

            const projectID = yield* Effect.gen(function* () {
              return (yield* Location.Service).project.id
            }).pipe(
              Effect.provide(
                AppNodeBuilder.build(Location.boundNode(Location.Ref.make({ directory: AbsolutePath.make(project) }))),
              ),
            )
            expect(
              yield* Effect.promise(() => fs.stat(path.join(tmp.path, "snapshot", projectID, Hash.fast(project)))),
            ).toBeDefined()
            expect(
              yield* Effect.promise(() => fs.stat(path.join(tmp.path, "snapshot", projectID, Hash.fast(linked)))),
            ).toBeDefined()
          }),
        (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
      ),
    { timeout: 15_000 },
  )
})

function snapshotLayer(data: string, directory: string) {
  return AppNodeBuilder.build(Snapshot.node, [
    Location.node.replace(Location.boundNode(Location.Ref.make({ directory: AbsolutePath.make(directory) }))),
    Global.node.replace(Global.layerWith({ data, config: path.join(data, "config") })),
  ])
}

function read(file: string) {
  return Effect.promise(() => fs.readFile(file, "utf8")).pipe(Effect.map((content) => content.replaceAll("\r\n", "\n")))
}

function exists(file: string) {
  return Effect.promise(() =>
    fs.stat(file).then(
      () => true,
      () => false,
    ),
  )
}

function looseObject(gitDirectory: string, oid: string) {
  return path.join(gitDirectory, "objects", oid.slice(0, 2), oid.slice(2))
}

// Makes an object look older than the default 14-day snapshot retention.
function age(file: string) {
  const old = new Date(Date.now() - 30 * 24 * 60 * 60 * 1000)
  return fs.utimes(file, old, old)
}

async function snapshotRepository(data: string) {
  const [repository] = await Array.fromAsync(new Bun.Glob("snapshot/*/*").scan({ cwd: data, onlyFiles: false }))
  if (!repository) throw new Error("snapshot repository not found")
  return path.join(data, repository)
}

async function listFiles(directory: string) {
  return (await Array.fromAsync(new Bun.Glob("**/*").scan({ cwd: directory }))).toSorted()
}

async function initGit(directory: string, commit = false) {
  await $`git init`.cwd(directory).quiet()
  await $`git -c core.fsmonitor=false add .`.cwd(directory).quiet()
  if (!commit) return
  await $`git -c user.email=test@supercode.test -c user.name=Test commit --no-gpg-sign -m initial`
    .cwd(directory)
    .quiet()
}
