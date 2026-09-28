export * as Snapshot from "./snapshot.js"

import { makeGlobalNode, makeLocationNode } from "@supercode/util/effect/app-node"
import path from "path"
import { Context, Duration, Effect, Fiber, Layer, Schedule, Schema, Scope } from "effect"
import { File } from "./file.js"
import { FSUtil } from "@supercode/util/fs-util"
import { Git } from "./git.js"
import { Global } from "@supercode/util/global"
import { Location } from "./location.js"
import { AbsolutePath, RelativePath } from "./schema.js"
import { ID } from "@supercode/schema/snapshot"
import { Hash } from "@supercode/util/hash"
import { State } from "./state.js"

export { ID }

export class Error extends Schema.TaggedError<Error>()("Snapshot.Error", {
  operation: Schema.Literals(["capture", "files", "diff", "restore"]),
  message: Schema.String,
  /** A requested snapshot was pruned by retention; the message is safe to show and nothing was changed. */
  unavailable: Schema.optional(Schema.Boolean),
  cause: Schema.optional(Schema.Defect()),
}) {}

export interface CompareInput {
  readonly from: ID
  readonly to: ID
}

export interface DiffInput extends CompareInput {
  readonly context?: number
  readonly paths?: readonly RelativePath[]
}

export interface RestoreInput {
  /** Paths are relative to the project root. */
  readonly files: ReadonlyMap<RelativePath, ID>
  /**
   * Restore a path only while its content in `current`, a fresh capture of the worktree, still matches its
   * content in its `expected` tree. A path with no expectation or with other content is left untouched, as is
   * a path both trees omit that exists on disk anyway, since no capture recorded what it holds.
   */
  readonly guard?: {
    readonly current: ID
    readonly expected: ReadonlyMap<RelativePath, ID>
  }
}

export type Editor = {
  configure: (enabled: boolean) => void
}

export interface Interface extends State.Transformable<Editor> {
  /**
   * Capture the current Location-scoped filesystem state as a content-addressed
   * tree. Returns `undefined` when snapshots are disabled or unsupported, and
   * fails when an enabled capture cannot complete.
   */
  readonly capture: () => Effect.Effect<ID | undefined, Error>

  /**
   * List project-relative paths changed between two captured trees without
   * loading file contents or generating patches.
   */
  readonly files: (input: CompareInput) => Effect.Effect<readonly RelativePath[], Error>

  /**
   * Generate structured per-file diffs between two captured trees. `context`
   * controls unchanged lines around each unified diff hunk.
   */
  readonly diff: (input: DiffInput) => Effect.Effect<readonly File.Diff[], Error>

  /**
   * Restore selected project-relative paths from their associated trees. A path
   * absent from its selected tree is removed; paths outside the map are untouched.
   * Returns the paths a guard kept unchanged.
   */
  readonly restore: (input: RestoreInput) => Effect.Effect<readonly RelativePath[], Error>

  /**
   * Maintain every snapshot repository not maintained within the last day: repack when Git's own
   * thresholds say so and prune unreferenced snapshots older than the retention window. Runs hourly
   * in the background; project repositories shared through alternates are never modified.
   */
  readonly maintain: () => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Snapshot") {}

const DIRECTORY = "snapshot"
const MAINTENANCE_STAMP = "supercode-maintenance"
const MAINTENANCE_INTERVAL = Duration.days(1)
const configuredRetentionDays = Number(process.env.SUPERCODE_SNAPSHOT_RETENTION_DAYS)
// Undo to a step whose snapshot is older than this may report the snapshot as unavailable.
const retentionDays = configuredRetentionDays > 0 ? configuredRetentionDays : 14

const maintain = Effect.fn("Snapshot.maintain")(function* (
  fs: FSUtil.Interface,
  git: Git.Interface,
  directory: string,
) {
  const projects = yield* fs.readDirectory(directory).pipe(Effect.orElseSucceed(() => []))
  const repositories = yield* Effect.forEach(projects, (project) =>
    fs.readDirectory(path.join(directory, project)).pipe(
      Effect.map((entries) => entries.map((entry) => AbsolutePath.make(path.join(directory, project, entry)))),
      Effect.orElseSucceed(() => []),
    ),
  )
  yield* Effect.forEach(
    repositories.flat(),
    (gitDirectory) =>
      Effect.gen(function* () {
        if (!(yield* fs.existsSafe(path.join(gitDirectory, "HEAD")))) return
        const stamp = path.join(gitDirectory, MAINTENANCE_STAMP)
        const last = Number(yield* fs.readFileStringSafe(stamp))
        if (Date.now() - last < Duration.toMillis(MAINTENANCE_INTERVAL)) return
        // Claim the run first so other processes sharing the data directory skip this repository.
        yield* fs.writeFileString(stamp, String(Date.now()))
        yield* git.repo.maintain({ gitDirectory, expire: Duration.days(retentionDays) })
      }).pipe(
        Effect.catch((cause) => Effect.logWarning("failed to maintain snapshot repository", { gitDirectory, cause })),
      ),
    { discard: true },
  )
})

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const git = yield* Git.Service
    const global = yield* Global.Service
    const location = yield* Location.Service
    const lifetime = yield* Scope.Scope
    const state = State.create<{ enabled: boolean }, Editor>({
      name: "snapshot",
      initial: () => ({ enabled: true }),
      editor: (editor) => ({
        configure: (enabled) => {
          editor.enabled = enabled
        },
      }),
    })
    // Cache a scope-owned fiber so caller cancellation stops waiting without poisoning shared initialization.
    const repositoryFiber = yield* Effect.cached(
      Effect.gen(function* () {
        const source = yield* git.repo.discover(location.project.directory)
        if (!source) return yield* new Error({ operation: "capture", message: "Project is not a Git repository" })
        const worktree = AbsolutePath.make(yield* fs.realPath(source.worktree).pipe(Effect.orDie))
        const gitDirectory = AbsolutePath.make(
          path.join(global.data, DIRECTORY, location.project.id, Hash.fast(worktree)),
        )
        const snapshotRepository = (yield* fs.existsSafe(path.join(gitDirectory, "HEAD")))
          ? new Git.Repository({ worktree, gitDirectory, commonDirectory: gitDirectory })
          : yield* git.repo
              .create({ worktree, gitDirectory, seed: source })
              .pipe(Effect.mapError((cause) => failure("capture", cause)))
        return { source, worktree, snapshotRepository }
      }).pipe(Effect.forkIn(lifetime)),
    )
    const repository = repositoryFiber.pipe(Effect.uninterruptible, Effect.flatMap(Fiber.join))

    const scope = Effect.fnUntraced(function* (worktree: AbsolutePath) {
      const relative = path.relative(worktree, location.directory)
      if (relative.startsWith("..") || path.isAbsolute(relative))
        return yield* new Error({ operation: "capture", message: "Location is outside the project" })
      return RelativePath.make(relative.replaceAll("\\", "/") || ".")
    })

    const enabled = () => location.vcs?.type === "git" && state.get().enabled

    const capture = Effect.fn("Snapshot.capture")(function* () {
      if (!enabled()) return undefined
      return yield* Effect.gen(function* () {
        const repo = yield* repository
        return ID.make(
          yield* git.tree.capture({
            repository: repo.snapshotRepository,
            scopes: [yield* scope(repo.worktree)],
            ignores: repo.source,
            maximumUntrackedFileBytes: 2 * 1024 * 1024,
          }),
        )
      }).pipe(Effect.mapError((cause) => failure("capture", cause)))
    })

    const comparison = Effect.fnUntraced(function* (operation: "files" | "diff", input: CompareInput) {
      const repo = yield* repository.pipe(Effect.mapError((cause) => failure(operation, cause)))
      return {
        source: repo.source,
        repository: repo.snapshotRepository,
        from: Git.TreeID.make(input.from),
        to: Git.TreeID.make(input.to),
      }
    })

    // Git fails on a pruned tree; report that as unavailable rather than as a repository fault.
    const compareFailure =
      (operation: "files" | "diff", compared: { repository: Git.Repository; from: Git.TreeID; to: Git.TreeID }) =>
      (cause: Git.OperationError) =>
        git.tree.missing({ repository: compared.repository, trees: [compared.from, compared.to] }).pipe(
          Effect.orElseSucceed(() => []),
          Effect.flatMap((missing) => Effect.fail(missing.length ? unavailable(operation) : failure(operation, cause))),
        )

    // Snapshots track every scoped file; the source repository's ignore rules decide what callers see.
    const ignored = Effect.fnUntraced(function* (
      operation: "files" | "diff",
      source: Git.Repository,
      paths: readonly RelativePath[],
    ) {
      return yield* git.index
        .ignored({ repository: source, paths })
        .pipe(Effect.mapError((cause) => failure(operation, cause)))
    })

    const files = Effect.fn("Snapshot.files")(function* (input: CompareInput) {
      const compared = yield* comparison("files", input)
      const changed = yield* git.tree
        .files({ repository: compared.repository, from: compared.from, to: compared.to })
        .pipe(Effect.catch(compareFailure("files", compared)))
      const skipped = yield* ignored("files", compared.source, changed)
      return changed.filter((file) => !skipped.has(file))
    })

    const diff = Effect.fn("Snapshot.diff")(function* (input: DiffInput) {
      if (input.paths?.length === 0) return []
      const compared = yield* comparison("diff", input)
      // Only an explicit selection becomes a pathspec; ignored paths are dropped from the result instead.
      const diffs = yield* git.tree
        .diff({
          repository: compared.repository,
          from: compared.from,
          to: compared.to,
          context: input.context,
          paths: input.paths,
        })
        .pipe(Effect.catch(compareFailure("diff", compared)))
      const skipped = yield* ignored(
        "diff",
        compared.source,
        diffs.map((file) => RelativePath.make(file.file)),
      )
      return diffs.filter((file) => !skipped.has(RelativePath.make(file.file)))
    })

    const plan = Effect.fnUntraced(function* (worktree: AbsolutePath, input: RestoreInput) {
      const files = new Map<RelativePath, Git.TreeID>()
      for (const [file, snapshot] of input.files) {
        const absolute = path.resolve(worktree, file)
        if (!FSUtil.contains(worktree, absolute))
          return yield* new Error({ operation: "restore", message: `Path escapes the project: ${file}` })
        files.set(file, Git.TreeID.make(snapshot))
      }
      return files
    })

    const restore = Effect.fn("Snapshot.restore")(function* (input: RestoreInput) {
      if (!enabled()) return yield* new Error({ operation: "restore", message: "Snapshots are disabled" })
      const repo = yield* repository.pipe(Effect.mapError((cause) => failure("restore", cause)))
      const files = yield* plan(repo.worktree, input)
      // Check every tree before touching the worktree so a pruned snapshot never leaves a partial restore.
      const missing = yield* git.tree
        .missing({ repository: repo.snapshotRepository, trees: Array.from(new Set(files.values())) })
        .pipe(Effect.mapError((cause) => failure("restore", cause)))
      if (missing.length) return yield* unavailable("restore")
      const kept = input.guard ? yield* changed(repo.snapshotRepository, files, input.guard) : []
      for (const file of kept) files.delete(file)
      yield* git.tree
        .restore({ repository: repo.snapshotRepository, files })
        .pipe(Effect.mapError((cause) => failure("restore", cause)))
      return kept
    })

    const changed = Effect.fnUntraced(function* (
      repository: Git.Repository,
      files: ReadonlyMap<RelativePath, Git.TreeID>,
      guard: NonNullable<RestoreInput["guard"]>,
    ) {
      const entries = (tree: ID, paths: readonly RelativePath[]) =>
        git.tree
          .entries({ repository, tree: Git.TreeID.make(tree), paths })
          .pipe(Effect.mapError((cause) => failure("restore", cause)))
      const paths = Array.from(files.keys())
      const current = yield* entries(guard.current, paths)
      const groups = new Map<ID, RelativePath[]>()
      for (const file of paths) {
        const tree = guard.expected.get(file)
        if (tree) groups.set(tree, [...(groups.get(tree) ?? []), file])
      }
      const expected = new Map(
        (yield* Effect.forEach(groups, ([tree, group]) => entries(tree, group))).flatMap((found) => Array.from(found)),
      )
      return yield* Effect.filter(paths, (file) => {
        if (!guard.expected.has(file) || current.get(file) !== expected.get(file)) return Effect.succeed(true)
        if (current.has(file)) return Effect.succeed(false)
        return fs.existsSafe(path.join(repository.worktree, file))
      })
    })

    return Service.of({
      transform: state.transform,
      reload: state.reload,
      capture,
      files,
      diff,
      restore,
      maintain: () => maintain(fs, git, path.join(global.data, DIRECTORY)),
    })
  }).pipe(Effect.withSpan("Snapshot.boot")),
)

const maintenanceLayer = Layer.effectDiscard(
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const git = yield* Git.Service
    const global = yield* Global.Service
    yield* maintain(fs, git, path.join(global.data, DIRECTORY)).pipe(
      Effect.repeat(Schedule.spaced(Duration.hours(1))),
      Effect.forkScoped,
    )
  }),
)

const maintenanceNode = makeGlobalNode({
  name: "snapshot-maintenance",
  layer: maintenanceLayer,
  deps: [FSUtil.node, Git.node, Global.node],
})

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [FSUtil.node, Git.node, Global.node, Location.node, maintenanceNode],
})

export const noopLayer = Layer.succeed(
  Service,
  Service.of({
    transform: () => Effect.succeed({ dispose: Effect.void }),
    reload: () => Effect.void,
    capture: () => Effect.undefined,
    files: () => Effect.succeed([]),
    diff: () => Effect.succeed([]),
    restore: () => Effect.succeed([]),
    maintain: () => Effect.void,
  }),
)

function unavailable(operation: Error["operation"]) {
  const kept = `snapshots are kept for ${retentionDays} days`
  return new Error({
    operation,
    unavailable: true,
    message:
      operation === "restore"
        ? `Cannot undo: the snapshot is no longer available (${kept}). No files were changed.`
        : `The snapshot is no longer available (${kept}).`,
  })
}

function failure(operation: Error["operation"], cause: unknown) {
  if (cause instanceof Error && cause.operation === operation) return cause
  return new Error({
    operation,
    message: cause instanceof globalThis.Error ? cause.message : String(cause),
    cause,
  })
}
