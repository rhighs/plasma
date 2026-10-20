import { index, integer, primaryKey, sqliteTable, text, uniqueIndex } from "drizzle-orm/sqlite-core"
import type { Event } from "@supercode/schema/event"
import type { Harness } from "@supercode/schema/harness"
import type { SessionID } from "@supercode/schema/session-id"
import { Timestamps } from "../database/schema.sql.js"
import { SessionTable } from "../session/sql.js"

export const HarnessSessionTable = sqliteTable("harness_session", {
  session_id: text()
    .$type<SessionID>()
    .primaryKey()
    .references(() => SessionTable.id, { onDelete: "cascade" }),
  provider: text().$type<Harness.Provider>().notNull(),
  ...Timestamps,
})

export const HarnessLogTable = sqliteTable(
  "harness_log",
  {
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    seq: integer().notNull(),
    event_id: text().$type<Event.ID>().notNull(),
    type: text().notNull(),
    data: text({ mode: "json" }).$type<Record<string, unknown>>().notNull(),
    time_created: integer().notNull(),
  },
  (table) => [
    primaryKey({ columns: [table.session_id, table.seq] }),
    uniqueIndex("harness_log_event_idx").on(table.event_id),
    index("harness_log_session_type_seq_idx").on(table.session_id, table.type, table.seq),
  ],
)

export const HarnessSnapshotTable = sqliteTable("harness_snapshot", {
  session_id: text()
    .$type<SessionID>()
    .primaryKey()
    .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
  watermark: integer().notNull(),
  lifecycle: text().$type<Harness.Lifecycle>().notNull(),
  freshness: text().$type<Harness.Freshness>().notNull(),
  conversation_id: text().$type<Harness.ConversationID>(),
  launch_id: text().$type<Harness.LaunchID>(),
  run_id: text().$type<Harness.RunID>(),
  recovery_reason: text(),
  time_updated: integer().notNull(),
})

export const HarnessConversationTable = sqliteTable(
  "harness_conversation",
  {
    id: text().$type<Harness.ConversationID>().primaryKey(),
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    provider: text().$type<Harness.Provider>().notNull(),
    time_identified: integer().notNull(),
  },
  (table) => [index("harness_conversation_session_idx").on(table.session_id)],
)

export const HarnessLaunchTable = sqliteTable(
  "harness_launch",
  {
    id: text().$type<Harness.LaunchID>().primaryKey(),
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    provider: text().$type<Harness.Provider>().notNull(),
    status: text().$type<"active" | "ended" | "recovery-required">().notNull(),
    reason: text(),
    exit_code: integer(),
    time_admitted: integer().notNull(),
    time_ended: integer(),
  },
  (table) => [index("harness_launch_session_idx").on(table.session_id)],
)

export const HarnessRunTable = sqliteTable(
  "harness_run",
  {
    id: text().$type<Harness.RunID>().primaryKey(),
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    launch_id: text()
      .$type<Harness.LaunchID>()
      .notNull()
      .references(() => HarnessLaunchTable.id, { onDelete: "cascade" }),
    text: text().notNull(),
    dispatch: text().$type<"admitted" | "intended" | "acknowledged" | "indeterminate">().notNull(),
    status: text().$type<"succeeded" | "failed" | "interrupted">(),
    reason: text(),
    time_admitted: integer().notNull(),
    time_updated: integer().notNull(),
  },
  (table) => [index("harness_run_session_idx").on(table.session_id)],
)

export const HarnessTranscriptTable = sqliteTable(
  "harness_transcript",
  {
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    run_id: text()
      .$type<Harness.RunID>()
      .notNull()
      .references(() => HarnessRunTable.id, { onDelete: "cascade" }),
    ordinal: integer().notNull(),
    kind: text().$type<Harness.TranscriptEntry["kind"]>().notNull(),
    text: text().notNull(),
    seq: integer().notNull(),
    time_created: integer().notNull(),
  },
  (table) => [
    primaryKey({ columns: [table.run_id, table.ordinal] }),
    index("harness_transcript_session_seq_idx").on(table.session_id, table.seq),
  ],
)

export const HarnessInteractionTable = sqliteTable(
  "harness_interaction",
  {
    id: text().$type<Harness.InteractionID>().primaryKey(),
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    run_id: text()
      .$type<Harness.RunID>()
      .notNull()
      .references(() => HarnessRunTable.id, { onDelete: "cascade" }),
    kind: text().$type<Harness.InteractionRequest["kind"]>().notNull(),
    prompt: text().notNull(),
    status: text().$type<"pending" | "settled" | "cancelled">().notNull(),
    outcome: text().$type<"accepted" | "declined">(),
    response_fingerprint: text().$type<Harness.InteractionResponseFingerprint>(),
    time_requested: integer().notNull(),
    time_updated: integer().notNull(),
  },
  (table) => [index("harness_interaction_session_status_idx").on(table.session_id, table.status)],
)

export const HarnessWorkTable = sqliteTable(
  "harness_work",
  {
    id: text().$type<Harness.WorkID>().primaryKey(),
    session_id: text()
      .$type<SessionID>()
      .notNull()
      .references(() => HarnessSessionTable.session_id, { onDelete: "cascade" }),
    run_id: text()
      .$type<Harness.RunID>()
      .notNull()
      .references(() => HarnessRunTable.id, { onDelete: "cascade" }),
    parent_id: text().$type<Harness.WorkID>(),
    title: text().notNull(),
    status: text().$type<Harness.WorkItem["status"]>().notNull(),
    time_observed: integer().notNull(),
    time_updated: integer().notNull(),
  },
  (table) => [index("harness_work_session_run_idx").on(table.session_id, table.run_id)],
)
