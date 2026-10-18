import { describe, expect } from "bun:test"
import { Project } from "@supercode/schema/project"
import { Session } from "@supercode/schema/session"
import { SessionMessage } from "@supercode/schema/session-message"
import { AbsolutePath } from "@supercode/core/schema"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { ProjectTable } from "@supercode/core/project/sql"
import { SessionHistory } from "@supercode/core/session/history"
import { SessionMessageTable, SessionTable } from "@supercode/core/session/sql"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { and, eq, gte } from "drizzle-orm"
import { DateTime, Effect, Schema } from "effect"
import { testEffect } from "./lib/effect"

const it = testEffect(AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node])))
const projectID = Project.ID.make("history-cache-project")
const sessionID = Session.ID.make("ses_history_cache")
const encode = Schema.encodeSync(SessionMessage.Info)

const user = (seq: number, text: string) => {
  const encoded = encode(
    SessionMessage.User.make({
      id: SessionMessage.ID.make(`msg_cache_${seq}`),
      type: "user",
      text,
      time: { created: DateTime.makeUnsafe(Date.UTC(2026, 0, 1) + seq) },
    }),
  )
  const { id, type, ...data } = encoded
  return {
    id: SessionMessage.ID.make(id),
    session_id: sessionID,
    type,
    seq,
    time_created: Date.UTC(2026, 0, 1) + seq,
    time_updated: 1,
    data,
  }
}

const texts = (messages: ReadonlyArray<SessionMessage.Info>) =>
  messages.map((message) => (message.type === "user" ? message.text : message.type))

const seed = Effect.gen(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values([{ id: projectID, worktree: AbsolutePath.make("/cache"), name: "cache", sandboxes: [] }])
    .run()
    .pipe(Effect.orDie)
  yield* db
    .insert(SessionTable)
    .values([{ id: sessionID, project_id: projectID, slug: "cache", directory: "/cache", version: "test" }])
    .run()
    .pipe(Effect.orDie)
  yield* db
    .insert(SessionMessageTable)
    .values([user(1, "one"), user(2, "two"), user(3, "three")])
    .run()
    .pipe(Effect.orDie)
  return db
})

const rewrite = (db: Database.Interface["db"], seq: number, text: string) =>
  db
    .update(SessionMessageTable)
    .set({ data: user(seq, text).data, time_updated: 1 })
    .where(eq(SessionMessageTable.id, SessionMessage.ID.make(`msg_cache_${seq}`)))
    .run()
    .pipe(Effect.orDie)

describe("SessionHistory cache", () => {
  it.effect("reflects appended, changed and deleted rows across repeated loads", () =>
    Effect.gen(function* () {
      const db = yield* seed
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual(["one", "two", "three"])

      yield* db
        .insert(SessionMessageTable)
        .values([user(4, "four")])
        .run()
        .pipe(Effect.orDie)
      yield* rewrite(db, 2, "two, but longer")
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual([
        "one",
        "two, but longer",
        "three",
        "four",
      ])

      yield* db
        .delete(SessionMessageTable)
        .where(and(eq(SessionMessageTable.session_id, sessionID), gte(SessionMessageTable.seq, 3)))
        .run()
        .pipe(Effect.orDie)
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual(["one", "two, but longer"])
    }),
  )

  it.effect("rereads a same-timestamp same-length rewrite once it is invalidated", () =>
    Effect.gen(function* () {
      const db = yield* seed
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual(["one", "two", "three"])

      yield* rewrite(db, 1, "uno")
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual(["one", "two", "three"])

      SessionHistory.invalidate(db, sessionID, SessionMessage.ID.make("msg_cache_1"))
      expect(texts(yield* SessionHistory.load(db, sessionID, "latest"))).toEqual(["uno", "two", "three"])
    }),
  )
})
