export * as SessionRevert from "./revert.js"

import { and, asc, eq, gt } from "drizzle-orm"
import { Effect, Schema } from "effect"
import { Database } from "../database/database.js"
import { Bus } from "../bus.js"
import { Instance } from "../instance/service.js"
import { RelativePath } from "../schema.js"
import { Snapshot } from "../snapshot.js"
import { SessionEvent } from "./event.js"
import { MessageNotFoundError } from "./error.js"
import { SessionMessage } from "./message.js"
import { SessionSchema } from "./schema.js"
import { SessionMessageTable } from "./sql.js"

export { MessageNotFoundError }

interface BoundaryInput {
  readonly sessionID: SessionSchema.ID
  readonly messageID: SessionMessage.ID
}

export const stage = Effect.fn("SessionRevert.stage")(function* (input: {
  session: SessionSchema.Info
  messageID: SessionMessage.ID
  files?: boolean
}) {
  const instances = yield* Instance.Service
  const database = yield* Database.Service
  const bus = yield* Bus.Service
  // Resolve the boundary first so an unknown message fails without scanning the worktree.
  const next = yield* plan(database.db, { sessionID: input.session.id, messageID: input.messageID })
  const undone = yield* reverted(database.db, input.session)

  return yield* Effect.gen(function* () {
    const snapshot = yield* Snapshot.Service
    const previous = input.session.revert?.snapshot ? Snapshot.ID.make(input.session.revert.snapshot) : undefined
    // A path is restored only while it still holds what this revert expects there: the staged revert's own result
    // for files it restored, otherwise the turn's last write. Anything else was edited since and is kept.
    const restore = new Map<RelativePath, Snapshot.ID>()
    const expected = new Map<RelativePath, Snapshot.ID>()
    if (previous)
      for (const [file, tree] of undone) {
        restore.set(file, previous)
        if (tree) expected.set(file, tree)
      }
    if (input.files !== false)
      for (const [file, step] of next) {
        if (!restore.has(file) && step.end) expected.set(file, step.end)
        restore.set(file, step.start)
      }
    // Never restore files without a checkpoint of the worktree to check them against and bring them back on redo.
    const current = yield* restore.size
      ? snapshot.capture()
      : snapshot.capture().pipe(Effect.orElseSucceed(() => undefined))
    if (restore.size && !current)
      return yield* new Snapshot.Error({ operation: "restore", message: "Snapshots are disabled" })
    const conflicts =
      current && restore.size ? yield* snapshot.restore({ files: restore, guard: { current, expected } }) : []
    const original = previous ?? current
    const revert = {
      messageID: input.messageID,
      snapshot: original,
      files: original ? yield* changes(snapshot, original, restore, new Set(conflicts)) : [],
      conflicts: conflicts.length ? conflicts : undefined,
    } satisfies SessionSchema.Info["revert"]
    yield* bus.publish(SessionEvent.RevertEvent.Staged, {
      sessionID: input.session.id,
      revert,
    })
    return revert
  }).pipe(instances.provide(input.session))
})

export const clear = Effect.fn("SessionRevert.clear")(function* (session: SessionSchema.Info) {
  const instances = yield* Instance.Service
  const database = yield* Database.Service
  const bus = yield* Bus.Service
  const undone = yield* reverted(database.db, session)
  yield* Effect.gen(function* () {
    const snapshot = yield* Snapshot.Service
    if (!session.revert) return
    const original = session.revert.snapshot ? Snapshot.ID.make(session.revert.snapshot) : undefined
    if (original && undone.size) {
      // Redo keeps files edited after the undo: a path is restored only while it still holds the undo's result.
      const current = yield* snapshot.capture()
      if (!current) return yield* new Snapshot.Error({ operation: "restore", message: "Snapshots are disabled" })
      const kept = yield* snapshot.restore({
        files: new Map(Array.from(undone.keys(), (file) => [file, original])),
        guard: {
          current,
          expected: new Map(Array.from(undone).flatMap(([file, tree]) => (tree ? [[file, tree] as const] : []))),
        },
      })
      if (kept.length)
        yield* Effect.logWarning("redo kept files edited after the undo", { sessionID: session.id, files: kept })
    }
    yield* bus.publish(SessionEvent.RevertEvent.Cleared, {
      sessionID: session.id,
    })
  }).pipe(instances.provide(session))
})

export const commit = Effect.fn("SessionRevert.commit")(function* (bus: Bus.Interface, session: SessionSchema.Info) {
  if (!session.revert) return
  yield* bus.publish(SessionEvent.RevertEvent.Committed, {
    sessionID: session.id,
    to: session.revert.messageID,
  })
})

const plan = Effect.fn("SessionRevert.plan")(function* (db: Database.Interface["db"], input: BoundaryInput) {
  const boundary = yield* db
    .select({ seq: SessionMessageTable.seq })
    .from(SessionMessageTable)
    .where(and(eq(SessionMessageTable.session_id, input.sessionID), eq(SessionMessageTable.id, input.messageID)))
    .get()
    .pipe(Effect.orDie)
  if (!boundary) return yield* new MessageNotFoundError(input)
  const rows = yield* db
    .select()
    .from(SessionMessageTable)
    .where(
      and(
        eq(SessionMessageTable.session_id, input.sessionID),
        eq(SessionMessageTable.type, "assistant"),
        gt(SessionMessageTable.seq, boundary.seq),
      ),
    )
    .orderBy(asc(SessionMessageTable.seq))
    .all()
    .pipe(Effect.orDie)
  const decode = Schema.decodeUnknownEffect(SessionMessage.Info)
  // Each path returns to the checkpoint before the first step that touched it, and is expected to still hold what
  // the last such step left behind.
  const files = new Map<RelativePath, { readonly start: Snapshot.ID; readonly end?: Snapshot.ID }>()
  for (const row of rows) {
    const message = yield* decode({ ...row.data, id: row.id, type: row.type }).pipe(Effect.orDie)
    if (message.type !== "assistant" || !message.snapshot?.start) continue
    const start = Snapshot.ID.make(message.snapshot.start)
    const end = message.snapshot.end ? Snapshot.ID.make(message.snapshot.end) : undefined
    for (const file of message.snapshot.files ?? []) files.set(file, { start: files.get(file)?.start ?? start, end })
  }
  return files
})

/** The staged revert's restored files, each with the tree it restored them to. */
const reverted = Effect.fnUntraced(function* (db: Database.Interface["db"], session: SessionSchema.Info) {
  const files = (session.revert?.files ?? []).map((file) => RelativePath.make(file.file))
  if (!session.revert || !files.length) return new Map<RelativePath, Snapshot.ID | undefined>()
  // Without the boundary nothing is known about what the files should hold, so the guard keeps them all.
  const steps = yield* plan(db, { sessionID: session.id, messageID: session.revert.messageID }).pipe(
    Effect.catchTag("Session.MessageNotFoundError", () => Effect.succeed(new Map())),
  )
  return new Map(files.map((file) => [file, steps.get(file)?.start]))
})

/** Restored paths now hold their target trees, so the revert's changes compare the original with those trees. */
const changes = Effect.fnUntraced(function* (
  snapshot: Snapshot.Interface,
  original: Snapshot.ID,
  restored: ReadonlyMap<RelativePath, Snapshot.ID>,
  kept: ReadonlySet<RelativePath>,
) {
  const targets = new Map<Snapshot.ID, RelativePath[]>()
  for (const [file, tree] of restored)
    if (tree !== original && !kept.has(file)) targets.set(tree, [...(targets.get(tree) ?? []), file])
  const diffs = yield* Effect.forEach(targets, ([to, paths]) => snapshot.diff({ from: original, to, paths }))
  return diffs.flat().toSorted((a, b) => (a.file < b.file ? -1 : a.file > b.file ? 1 : 0))
})
