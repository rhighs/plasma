import { CommandLog } from "@supercode/remote/command-log"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * The command log against a real SQLite file.
 *
 * The whole point of this table is the case where the process died mid-command,
 * so the tests drive the table directly rather than a mock — including opening
 * the same file twice, which is what a restart looks like.
 */
const fresh = () => CommandLog.make(join(mkdtempSync(join(tmpdir(), "supercode-remote-log-")), "commands.db"))

describe("command log", () => {
  test("a first claim is fresh and a second is not", async () => {
    const log = await Effect.runPromise(fresh())
    const first = await Effect.runPromise(log.claim({ idem: "m1", method: "session.prompt" }))
    const second = await Effect.runPromise(log.claim({ idem: "m1", method: "session.prompt" }))

    expect(first.fresh).toBe(true)
    expect(first.entry.status).toBe("pending")
    expect(second.fresh).toBe(false)
    expect(second.entry.idem).toBe("m1")
    await Effect.runPromise(log.close)
  })

  test("the second claim returns the recorded outcome, not a rerun", async () => {
    const log = await Effect.runPromise(fresh())
    await Effect.runPromise(log.claim({ idem: "m1", method: "session.prompt", sessionID: "sc_1" }))
    await Effect.runPromise(log.complete("m1", JSON.stringify({ admitted: true })))

    const replayed = await Effect.runPromise(log.claim({ idem: "m1", method: "session.prompt", sessionID: "sc_1" }))
    expect(replayed.fresh).toBe(false)
    expect(replayed.entry.status).toBe("done")
    expect(JSON.parse(replayed.entry.result ?? "null")).toEqual({ admitted: true })
    await Effect.runPromise(log.close)
  })

  test("a command whose outcome was never observed is unknown, not failed", async () => {
    const path = join(mkdtempSync(join(tmpdir(), "supercode-remote-log-")), "commands.db")
    const before = await Effect.runPromise(CommandLog.make(path))
    await Effect.runPromise(before.claim({ idem: "m1", method: "session.prompt" }))
    // The process dies here, without completing or failing the command.
    await Effect.runPromise(before.close)

    const after = await Effect.runPromise(CommandLog.make(path))
    const entry = await Effect.runPromise(after.get("m1"))
    expect(entry?.status).toBe("pending")

    // The next process cannot know whether it ran, so it says so.
    await Effect.runPromise(after.abandon("m1"))
    expect((await Effect.runPromise(after.get("m1")))?.status).toBe("unknown")
    await Effect.runPromise(after.close)
  })

  test("abandoning never overwrites a recorded outcome", async () => {
    const log = await Effect.runPromise(fresh())
    await Effect.runPromise(log.claim({ idem: "m1", method: "session.prompt" }))
    await Effect.runPromise(log.complete("m1", JSON.stringify({ admitted: true })))
    await Effect.runPromise(log.abandon("m1"))
    expect((await Effect.runPromise(log.get("m1")))?.status).toBe("done")
    await Effect.runPromise(log.close)
  })

  test("pruning drops everything at or before the cutoff and keeps what is inside the window", async () => {
    const log = await Effect.runPromise(fresh())
    await Effect.runPromise(log.claim({ idem: "a", method: "session.prompt" }))
    await Effect.runPromise(log.claim({ idem: "b", method: "session.prompt" }))

    // A window wider than the age of these entries keeps them, which is the
    // behaviour a retention policy actually relies on.
    expect(await Effect.runPromise(log.prune(60_000))).toBe(0)
    expect(await Effect.runPromise(log.get("a"))).toBeDefined()

    // A zero window means "everything up to now", and is inclusive so that a
    // same-millisecond entry is not left behind by accident.
    expect(await Effect.runPromise(log.prune(0))).toBe(2)
    expect(await Effect.runPromise(log.get("a"))).toBeUndefined()
    expect(await Effect.runPromise(log.get("b"))).toBeUndefined()
    await Effect.runPromise(log.close)
  })

  test("once() runs the work on the first call and replays the outcome afterwards", async () => {
    const log = await Effect.runPromise(fresh())
    let runs = 0
    const work = Effect.sync(() => {
      runs += 1
      return { admitted: true }
    })

    const first = await Effect.runPromise(CommandLog.once(log, { idem: "c1", method: "session.prompt" }, work))
    const second = await Effect.runPromise(CommandLog.once(log, { idem: "c1", method: "session.prompt" }, work))

    expect(runs).toBe(1)
    expect(first.replayed).toBe(false)
    expect(second.replayed).toBe(true)
    expect(second.result).toBe(first.result)
    await Effect.runPromise(log.close)
  })

  test("once() records an unobserved outcome as unknown rather than failed", async () => {
    const log = await Effect.runPromise(fresh())
    await Effect.runPromise(
      CommandLog.once(log, { idem: "c1", method: "session.prompt" }, Effect.fail(new Error("died mid-flight"))).pipe(
        Effect.catch(() => Effect.void),
      ),
    )
    expect((await Effect.runPromise(log.get("c1")))?.status).toBe("unknown")
    await Effect.runPromise(log.close)
  })
})
