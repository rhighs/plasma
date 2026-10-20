export * as Outbox from "./outbox.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Database } from "bun:sqlite"
import { Effect, Schema } from "effect"

/**
 * Events the connector produced while the control plane was unreachable. This is a
 * live-continuity buffer, not a store of record: a client that comes back refetches
 * the durable transcript itself.
 *
 * Both bounds evict frames. A drop is never silent: it is `owed` from the moment it
 * happens until `resync_required` has gone out. The buffer is a file, so a restart
 * keeps an outage's owed marker, and retention runs when the file opens.
 */
export const maxFrames = 4_096
export const maxAgeMillis = 15 * 60_000

export interface Entry {
  /** Insertion order within the buffer; also the handle `ack` takes. */
  readonly seq: number
  readonly frame: RemoteFrame.Event
  readonly created: number
}

export interface Append {
  /** Frames this write evicted. Non-zero means a resync marker is now owed. */
  readonly dropped: number
}

export interface Batch {
  /**
   * True while a resync marker is owed, including one this read just created —
   * `read` is where the age bound can finally bite, so the marker has to be
   * part of its answer. Report it before replaying `frames`: a client may
   * resync twice, but it must not splice a transcript around a hole.
   */
  readonly resync: boolean
  /** Oldest first, at most `limit`. Empty is an answer, not an error. */
  readonly frames: ReadonlyArray<Entry>
}

export interface Interface {
  readonly append: (frame: RemoteFrame.Event) => Effect.Effect<Append>
  readonly read: (limit: number) => Effect.Effect<Batch>
  /** Drops frames the control plane has taken. Returns how many were still there. */
  readonly ack: (seqs: ReadonlyArray<number>) => Effect.Effect<number>
  /** Clears the owed marker, once the control plane has been told. */
  readonly resyncReported: Effect.Effect<void>
  readonly close: Effect.Effect<void>
}

interface Row {
  readonly seq: number
  readonly frame_json: string
  readonly created_at: number
}

const EventJson = Schema.fromJsonString(RemoteFrame.Event)

export function make(path: string): Effect.Effect<Interface> {
  return Effect.sync(() => {
    const db = new Database(path)
    db.run("PRAGMA journal_mode = WAL")
    db.run(`
      CREATE TABLE IF NOT EXISTS outbox (
        seq        integer PRIMARY KEY AUTOINCREMENT,
        frame_json text NOT NULL,
        created_at bigint NOT NULL
      )
    `)
    db.run("CREATE INDEX IF NOT EXISTS outbox_created_idx ON outbox (created_at)")
    // One row, present only while a drop is owed.
    db.run(`
      CREATE TABLE IF NOT EXISTS outbox_resync (
        id integer PRIMARY KEY CHECK (id = 1)
      )
    `)

    // The age cutoff is inclusive: a frame exactly maxAgeMillis old is out.
    const trim = () => {
      const aged = db.run("DELETE FROM outbox WHERE created_at <= ?", [Date.now() - maxAgeMillis])
      const excess = db.run(
        `DELETE FROM outbox
         WHERE seq <= (SELECT seq FROM outbox ORDER BY seq DESC LIMIT 1 OFFSET ?)`,
        [maxFrames],
      )
      return aged.changes + excess.changes
    }

    const record = () => db.run("INSERT INTO outbox_resync (id) VALUES (1) ON CONFLICT (id) DO NOTHING")

    const trimAndRecord = () => {
      const dropped = trim()
      if (dropped > 0) record()
    }

    trimAndRecord()

    const owed = () =>
      (db.query("SELECT EXISTS (SELECT 1 FROM outbox_resync WHERE id = 1) AS owed").get() as { owed: number }).owed ===
      1

    const entry = (value: Row): Entry => ({
      seq: Number(value.seq),
      // A row this file did not write is a defect, not data to handle: better
      // to stop than to hand out a frame whose type is a lie.
      frame: Schema.decodeUnknownSync(EventJson)(value.frame_json),
      created: Number(value.created_at),
    })

    const append: Interface["append"] = (frame) =>
      Effect.sync(() => {
        db.run("INSERT INTO outbox (frame_json, created_at) VALUES (?, ?)", [JSON.stringify(frame), Date.now()])
        // Trim after the insert, so the write that overflows is the write that
        // pays for the room it took.
        const dropped = trim()
        if (dropped > 0) record()
        return { dropped }
      })

    const read: Interface["read"] = (limit) =>
      Effect.sync(() => {
        trimAndRecord()
        const frames = db.query("SELECT * FROM outbox ORDER BY seq LIMIT ?").all(limit) as ReadonlyArray<Row>
        return { resync: owed(), frames: frames.map(entry) } satisfies Batch
      })

    const remove = db.query("DELETE FROM outbox WHERE seq = ?")
    const ack: Interface["ack"] = (seqs) =>
      Effect.sync(() => seqs.reduce((removed, seq) => removed + remove.run(seq).changes, 0))

    return {
      append,
      read,
      ack,
      resyncReported: Effect.sync(() => {
        db.run("DELETE FROM outbox_resync WHERE id = 1")
      }),
      close: Effect.sync(() => db.close()),
    } satisfies Interface
  })
}
