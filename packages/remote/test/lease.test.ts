import { ConnectorLease } from "@supercode/remote/lease"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * One connector per machine.
 *
 * Two connectors for one machine share its outbox and trade the socket back and
 * forth, so the second one has to be refused rather than started. The lease is
 * taken against the connector's own directory, which is what makes it per
 * machine.
 */
const directory = () => mkdtempSync(join(tmpdir(), "supercode-remote-lease-"))

describe("connector lease", () => {
  test("a second connector for the same machine is refused", async () => {
    const held = await Effect.runPromise(ConnectorLease.acquire(directory()))
    const where = directory()
    const first = await Effect.runPromise(ConnectorLease.acquire(where))

    const second = await Effect.runPromise(ConnectorLease.acquire(where).pipe(Effect.flip))
    expect(second._tag).toBe("RemoteConnectorAlreadyRunning")
    expect(second.message).toContain("already running")

    await Effect.runPromise(Effect.promise(() => first.release()))
    await Effect.runPromise(Effect.promise(() => held.release()))
  })

  test("the lease is released, so a connector can be restarted", async () => {
    const where = directory()
    const held = await Effect.runPromise(ConnectorLease.acquire(where))
    await Effect.runPromise(Effect.promise(() => held.release()))

    // Starting again after the first exits is the normal case, not an error.
    const next = await Effect.runPromise(ConnectorLease.acquire(where))
    await Effect.runPromise(Effect.promise(() => next.release()))
  })

  test("a different machine is not blocked by this one", async () => {
    const first = await Effect.runPromise(ConnectorLease.acquire(directory()))
    const second = await Effect.runPromise(ConnectorLease.acquire(directory()))
    await Effect.runPromise(Effect.promise(() => first.release()))
    await Effect.runPromise(Effect.promise(() => second.release()))
  })
})
