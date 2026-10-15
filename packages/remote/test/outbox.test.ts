import { Outbox } from "@supercode/remote/outbox"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { Database } from "bun:sqlite"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * The outbox against a real SQLite file.
 *
 * What this module does only matters when nobody is listening, so the tests
 * drive the table directly: reopening the same file, which is what a restart
 * looks like, and ageing rows by hand, which is what a long outage looks like.
 */
const path = (name: string) => join(mkdtempSync(join(tmpdir(), "supercode-remote-outbox-")), name)

const evt = (seq: number): RemoteFrame.Event => ({
  t: "evt",
  session_id: "sc_1",
  event_seq: seq,
  event: { seq },
})

/** What an outage does to rows: time passes over them. */
const age = (file: string, byMillis = Outbox.maxAgeMillis + 60_000) => {
  const db = new Database(file)
  db.run("UPDATE outbox SET created_at = created_at - ?", [byMillis])
  db.close()
}

describe("outbox", () => {
  test("a first write is retained in order, with nothing owed", async () => {
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const appended = await Effect.runPromise(outbox.append(evt(7)))
    expect(appended.dropped).toBe(0)

    const batch = await Effect.runPromise(outbox.read(10))
    expect(batch.frames.map((entry) => entry.frame)).toEqual([evt(7)])
    expect(batch.resync).toBe(false)
    await Effect.runPromise(outbox.close)
  })

  test("retention by count drops the oldest frames and owes a resync", async () => {
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const total = Outbox.maxFrames + 3
    for (const seq of Array.from({ length: total }, (_, index) => index)) {
      await Effect.runPromise(outbox.append(evt(seq)))
    }

    const batch = await Effect.runPromise(outbox.read(total))
    expect(batch.frames).toHaveLength(Outbox.maxFrames)
    expect(batch.frames[0]?.frame.event_seq).toBe(3)
    expect(batch.frames.at(-1)?.frame.event_seq).toBe(total - 1)
    expect(batch.resync).toBe(true)
    await Effect.runPromise(outbox.close)
  })

  test("retention by age drops entries the link has outgrown", async () => {
    const file = path("outbox.db")
    const before = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(before.append(evt(1)))
    await Effect.runPromise(before.append(evt(2)))
    await Effect.runPromise(before.close)
    age(file)

    const after = await Effect.runPromise(Outbox.make(file))
    const batch = await Effect.runPromise(after.read(10))
    expect(batch.frames).toEqual([])
    expect(batch.resync).toBe(true)
    await Effect.runPromise(after.close)
  })

  test("reading an empty buffer is an answer, not an error", async () => {
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    const batch = await Effect.runPromise(outbox.read(10))
    expect(batch.frames).toEqual([])
    expect(batch.resync).toBe(false)
    await Effect.runPromise(outbox.close)
  })

  test("the file survives reopening, so a restart is a pause rather than a gap", async () => {
    const file = path("outbox.db")
    const before = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(before.append(evt(1)))
    await Effect.runPromise(before.append(evt(2)))
    await Effect.runPromise(before.close)

    const after = await Effect.runPromise(Outbox.make(file))
    const batch = await Effect.runPromise(after.read(10))
    expect(batch.frames.map((entry) => entry.frame.event_seq)).toEqual([1, 2])
    expect(batch.resync).toBe(false)
    await Effect.runPromise(after.close)
  })

  test("ack drops only what the control plane has taken", async () => {
    const outbox = await Effect.runPromise(Outbox.make(path("outbox.db")))
    await Effect.runPromise(outbox.append(evt(1)))
    await Effect.runPromise(outbox.append(evt(2)))

    const first = await Effect.runPromise(outbox.read(1))
    expect(first.frames.map((entry) => entry.frame.event_seq)).toEqual([1])
    expect(await Effect.runPromise(outbox.ack(first.frames.map((entry) => entry.seq)))).toBe(1)

    const rest = await Effect.runPromise(outbox.read(10))
    expect(rest.frames.map((entry) => entry.frame.event_seq)).toEqual([2])
    await Effect.runPromise(outbox.close)
  })

  test("an owed marker stays owed until the control plane has been told", async () => {
    const file = path("outbox.db")
    const before = await Effect.runPromise(Outbox.make(file))
    await Effect.runPromise(before.append(evt(1)))
    await Effect.runPromise(before.close)
    age(file)

    const after = await Effect.runPromise(Outbox.make(file))
    expect((await Effect.runPromise(after.read(10))).resync).toBe(true)
    // Reading does not clear it; only reporting to the control plane does.
    expect((await Effect.runPromise(after.read(10))).resync).toBe(true)
    await Effect.runPromise(after.resyncReported)
    expect((await Effect.runPromise(after.read(10))).resync).toBe(false)
    await Effect.runPromise(after.close)
  })
})
