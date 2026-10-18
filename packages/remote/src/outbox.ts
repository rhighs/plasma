export * as Outbox from "./outbox.js"

import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Database } from "bun:sqlite"
import { Effect, Schema } from "effect"

/**
 * Events the connector produced while the control plane was unreachable.
 *
 * The link drops for ordinary reasons — a redeploy, a laptop that lost the
 * network, a rollback — and the local server's event stream is volatile: a
 * consumer that is not there when an event is published never sees it. Holding
 * the frames locally is what turns that into a pause rather than a hole in the
 * transcript a remote client is watching.
 *
 * This is a live-continuity buffer, not a store of record. The durable
 * transcript is the machine's message projection, and a client that comes back
 * refetches it from its own anchor (plan D4). So the buffer is sized for the
 * outage it can actually cover, and both bounds are numbers rather than an
 * adjective:
 *
 * - `maxFrames` = 4096, the bound the server already puts on one subscriber's
 *   event queue (`EventFeed.SubscriberCapacity`). Reusing it means the outbox
 *   holds the same window a live subscriber was allowed to accumulate, and it
 *   is what bounds the file: at most 4096 frames are ever on disk.
 * - `maxAgeMillis` = 15 minutes, chosen against the outages this has to cover.
 *   A Coolify redeploy is a minute or two, the link's reconnect backoff tops
 *   out at 30 seconds and the control plane's heartbeat timeout is 15 seconds,
 *   so a quarter hour covers a redeploy plus backoff plus a person noticing.
 *   Past that, replaying stale live frames is worse than the explicit resync
 *   the marker already asks for, so frames expire even when the count bound
 *   would have had room for them.
 *
 * Either bound can evict a frame, and an eviction has consequences: the frames
 * after the hole are only meaningful to a client that refetches first. So a
 * drop is never silent. Three fates, made explicit rather than implied:
 *
 * - `held`     in the file, waiting for the link
 * - `dropped`  evicted by retention; never delivered
 * - `owed` → `reported`  the record of a drop, until the marker has been sent
 *
 * A drop is `owed` the moment it happens and stays `owed` until the connector
 * has actually put `resync_required` on the wire — reason `queue_overflow` —
 * and called `resyncReported`. A crash between those repeats the marker —
 * harmless, a client may resync twice — while clearing it early would lose it,
 * which is not. There is no fourth fate: a drop nobody reports is the silent
 * gap this file exists to prevent.
 *
 * The buffer is a file, not memory, so it survives a connector restart. A
 * restart during an outage is not a reason to forget the outage — crashing or
 * being restarted is one of the ordinary ways a link goes away — and clearing
 * on boot would turn every restart into exactly that unreported gap. Retention
 * is applied when the file opens, so surviving a restart cannot resurrect
 * frames the bounds have already expired.
 *
 * Rows carry no machine id: one connector has one identity, and the path it
 * opens is the unit that must be given the pairing's lifetime.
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
    // One row, present only while something is owed. Inserting it is the
    // "owed" transition and deleting it is the "reported" one; no row is the
    // normal quiet state, so the table never needs a count nobody reads.
    db.run(`
      CREATE TABLE IF NOT EXISTS outbox_resync (
        id integer PRIMARY KEY CHECK (id = 1)
      )
    `)

    // The age cutoff is inclusive: a frame exactly maxAgeMillis old is out,
    // so the bound reads the same at every touch — inside the window stays, at
    // the edge goes. The count deletion keeps the newest maxFrames rows, and
    // its offset subquery returns null (deleting nothing) while the buffer is
    // inside the bound.
    const trim = () => {
      const aged = db.run("DELETE FROM outbox WHERE created_at <= ?", [Date.now() - maxAgeMillis])
      const excess = db.run(
        `DELETE FROM outbox
         WHERE seq <= (SELECT seq FROM outbox ORDER BY seq DESC LIMIT 1 OFFSET ?)`,
        [maxFrames],
      )
      return aged.changes + excess.changes
    }

    // One marker covers every hole the client has not been told about yet, so
    // recording a drop that is already recorded is a no-op rather than a
    // second marker.
    const record = () => db.run("INSERT INTO outbox_resync (id) VALUES (1) ON CONFLICT (id) DO NOTHING")

    const trimAndRecord = () => {
      const dropped = trim()
      if (dropped > 0) record()
    }

    // Opening the file applies retention, so a restart or a file untouched for
    // a day cannot replay frames the bounds have already expired.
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
