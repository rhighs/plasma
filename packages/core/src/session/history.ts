import { and, asc, desc, eq, getTableColumns, gte, inArray, or, sql } from "drizzle-orm"
import { Effect, Schema } from "effect"
import { Database } from "../database/database.js"
import { MessageDecodeError } from "./error.js"
import { SessionMessage } from "./message.js"
import { SessionSchema } from "./schema.js"
import { Instructions } from "../instructions/index.js"
import { InstructionState } from "./instruction-state.js"
import { SessionProviderContext } from "./provider-context.js"
import { SessionMessageTable } from "./sql.js"

type DatabaseService = Database.Interface["db"]

const decode = Schema.decodeUnknownEffect(SessionMessage.Info)

/**
 * Which completed compactions bound a history read. Local summaries always do. Native
 * windows do for model-neutral readers (`latest`), never for the original transcript
 * (`local`), and only when the target model can replay them (a provenance).
 */
export type Boundary = "latest" | "local" | SessionProviderContext.Provenance

const replayable = (message: SessionMessage.Info, boundary: Boundary) =>
  !SessionProviderContext.isCheckpoint(message) ||
  boundary === "latest" ||
  (boundary !== "local" && SessionProviderContext.compatible(message.providerContext.provenance, boundary))

export const latestCompaction = Effect.fnUntraced(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
  boundary: Boundary,
) {
  return yield* db
    .select({ seq: SessionMessageTable.seq })
    .from(SessionMessageTable)
    .where(
      and(
        eq(SessionMessageTable.session_id, sessionID),
        eq(SessionMessageTable.type, "compaction"),
        sql`json_extract(${SessionMessageTable.data}, '$.status') = 'completed'`,
        boundary === "latest"
          ? undefined
          : or(
              sql`json_extract(${SessionMessageTable.data}, '$.providerContext') is null`,
              boundary === "local"
                ? undefined
                : and(
                    ...Object.entries(boundary).map(
                      ([key, value]) =>
                        sql`json_extract(${SessionMessageTable.data}, ${`$.providerContext.provenance.${key}`}) = ${value}`,
                    ),
                  ),
            ),
      ),
    )
    .orderBy(desc(SessionMessageTable.seq))
    .limit(1)
    .get()
    .pipe(Effect.orDie)
})

export const decodeMessageRow = (row: typeof SessionMessageTable.$inferSelect) =>
  decode({ ...row.data, id: row.id, type: row.type }).pipe(
    Effect.tap((message) =>
      SessionProviderContext.isCheckpoint(message)
        ? SessionProviderContext.validate(message.providerContext)
        : Effect.void,
    ),
    Effect.mapError(
      () =>
        new MessageDecodeError({
          sessionID: SessionSchema.ID.make(row.session_id),
          messageID: SessionMessage.ID.make(row.id),
        }),
    ),
  )

// Decoded messages are reused across model steps so each step only reads and decodes rows that are new
// or changed. A row is reused only while both its time_updated and its stored JSON length still match;
// the projector also invalidates rows it rewrites, which covers same-millisecond same-length updates.
type Cached = { readonly updated: number; readonly size: number; readonly message: SessionMessage.Info }
const cache = new WeakMap<DatabaseService, Map<SessionSchema.ID, Map<string, Cached>>>()
const cachedSessions = 32
const fullReadThreshold = 256

function sessionCache(db: DatabaseService, sessionID: SessionSchema.ID) {
  const sessions = cache.get(db) ?? new Map<SessionSchema.ID, Map<string, Cached>>()
  cache.set(db, sessions)
  const existing = sessions.get(sessionID) ?? new Map<string, Cached>()
  sessions.delete(sessionID)
  sessions.set(sessionID, existing)
  if (sessions.size > cachedSessions) sessions.delete(sessions.keys().next().value!)
  return existing
}

export function invalidate(db: DatabaseService, sessionID: SessionSchema.ID, messageID?: string) {
  const sessions = cache.get(db)
  if (!sessions) return
  if (messageID === undefined) return void sessions.delete(sessionID)
  sessions.get(sessionID)?.delete(messageID)
}

const messageEntries = Effect.fnUntraced(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
  boundary: Boundary,
) {
  const compaction = yield* latestCompaction(db, sessionID, boundary)
  const range = and(
    eq(SessionMessageTable.session_id, sessionID),
    compaction ? gte(SessionMessageTable.seq, compaction.seq) : undefined,
  )
  const size = sql<number>`octet_length(${SessionMessageTable.data})`
  const heads = yield* db
    .select({
      id: SessionMessageTable.id,
      seq: SessionMessageTable.seq,
      updated: SessionMessageTable.time_updated,
      size,
    })
    .from(SessionMessageTable)
    .where(range)
    .orderBy(asc(SessionMessageTable.seq))
    .all()
    .pipe(Effect.orDie)
  const cached = sessionCache(db, sessionID)
  const stale = heads.filter((head) => {
    const entry = cached.get(head.id)
    return !entry || entry.updated !== head.updated || entry.size !== head.size
  })
  const rows =
    stale.length === 0
      ? []
      : yield* db
          .select({ row: getTableColumns(SessionMessageTable), size })
          .from(SessionMessageTable)
          .where(
            stale.length > fullReadThreshold
              ? range
              : and(
                  eq(SessionMessageTable.session_id, sessionID),
                  inArray(
                    SessionMessageTable.id,
                    stale.map((head) => head.id),
                  ),
                ),
          )
          .all()
          .pipe(Effect.orDie)
  yield* Effect.forEach(
    rows,
    (read) =>
      decodeMessageRow(read.row).pipe(
        Effect.map((message) => cached.set(read.row.id, { updated: read.row.time_updated, size: read.size, message })),
      ),
    { discard: true },
  )
  if (cached.size > heads.length) {
    const live = new Set<string>(heads.map((head) => head.id))
    cached.forEach((_, id) => {
      if (!live.has(id)) cached.delete(id)
    })
  }
  // A row deleted between the two reads (a concurrent revert) is simply absent.
  const entries = heads.flatMap((head) => {
    const entry = cached.get(head.id)
    return entry ? [{ seq: head.seq, message: entry.message }] : []
  })
  // Re-expansion may cross a native checkpoint whose completion already advanced the instruction
  // epoch: the baseline supersedes the chronological updates before it. Forks seed their baseline
  // at sequence 0 but retain parent sequences, so the copied checkpoint still retires them.
  const native = entries.findLast((entry) => SessionProviderContext.isCheckpoint(entry.message))
  // Skipped native checkpoints are not textual summaries. Their original transcript remains available.
  return entries.filter(
    (entry) =>
      !(entry.message.type === "system" && native && entry.seq < native.seq) && replayable(entry.message, boundary),
  )
})

export const load = Effect.fn("SessionHistory.load")(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
  boundary: Boundary,
) {
  return (yield* messageEntries(db, sessionID, boundary)).map((entry) => entry.message)
})

export const entriesForRunner = Effect.fn("SessionHistory.entriesForRunner")(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
  instructions: Instructions.List,
  boundary: Boundary,
) {
  return yield* db
    .transaction(() =>
      Effect.gen(function* () {
        const messages = yield* messageEntries(db, sessionID, boundary)
        return {
          initial: yield* InstructionState.initial(db, sessionID, instructions),
          entries: messages,
        }
      }),
    )
    .pipe(Effect.orDie)
})

export const preview = Effect.fn("SessionHistory.preview")(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
  instructions: Instructions.List,
  boundary: Boundary,
) {
  const observed = yield* Instructions.read(instructions)
  return yield* db
    .transaction(() =>
      Effect.gen(function* () {
        const messages = yield* messageEntries(db, sessionID, boundary)
        // An active assistant may contain an unresolved tool call, so only preview the settled prefix.
        const unsettled = messages.findIndex(
          (entry) => entry.message.type === "assistant" && entry.message.time.completed === undefined,
        )
        const settled = unsettled === -1 ? messages : messages.slice(0, unsettled)
        const assembled = yield* InstructionState.preview(db, sessionID, instructions, observed)
        return {
          initial: assembled.initial,
          initialParts: assembled.parts,
          messages: settled.map((entry) => entry.message),
          instructionUpdate: assembled.update,
        }
      }),
    )
    .pipe(Effect.catch((error) => (error instanceof Instructions.InitializationBlocked ? error : Effect.die(error))))
})

/** Returns the session's first user message. */
export const firstUserMessage = Effect.fn("SessionHistory.firstUserMessage")(function* (
  db: DatabaseService,
  sessionID: SessionSchema.ID,
) {
  const row = yield* db
    .select()
    .from(SessionMessageTable)
    .where(and(eq(SessionMessageTable.session_id, sessionID), eq(SessionMessageTable.type, "user")))
    .orderBy(asc(SessionMessageTable.seq))
    .get()
    .pipe(Effect.orDie)
  if (!row) return undefined
  const message = yield* decodeMessageRow(row).pipe(Effect.orElseSucceed(() => undefined))
  return message?.type === "user" ? message : undefined
})

export * as SessionHistory from "./history.js"
