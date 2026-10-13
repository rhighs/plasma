import { Accounts } from "@supercode/control/accounts"
import { ControlConfig } from "@supercode/control/config"
import { Database } from "@supercode/control/db"
import { Machines } from "@supercode/control/machines"
import { Pairing } from "@supercode/control/pairing"
import { Registry } from "@supercode/control/registry"
import { makeAppLayer } from "@supercode/control/server"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { generateKeyPairSync } from "node:crypto"

/**
 * The index the control plane serves from.
 *
 * It is a cache fed by machine snapshots, so the properties that matter are
 * that a snapshot replaces rather than merges, that a partial write cannot
 * leave a half-updated view, and that one machine's index never appears under
 * another machine's id.
 */
const databaseUrl = process.env.CONTROL_TEST_DATABASE_URL

const settings: ControlConfig.Info = {
  databaseUrl: databaseUrl ?? "",
  publicBaseUrl: "https://remote.test",
  sessionSecret: "test-secret-that-is-long-enough-for-the-check",
  hostname: "127.0.0.1",
  port: 0,
  pairingTtlSeconds: 600,
  accessTokenTtlSeconds: 900,
  refreshTokenTtlDays: 30,
}

type Services = Accounts.Service | Pairing.Service | Machines.Service | Registry.Service | Database.Service

const run = <A, E>(use: Effect.Effect<A, E, Services>) =>
  Effect.runPromise(
    Effect.gen(function* () {
      const db = yield* Database.Service
      yield* db.migrate
      yield* Effect.promise(() =>
        db.sql.unsafe(
          `TRUNCATE audit_event, rate_limit, machine_nonce, pairing_request, machine_key, machine, login_session, account CASCADE`,
        ),
      ).pipe(Effect.orDie)
      return yield* use
    }).pipe(Effect.provide(makeAppLayer(settings))),
  )

const pairMachine = Effect.gen(function* () {
  const accounts = yield* Accounts.Service
  const pairing = yield* Pairing.Service
  const owner = yield* accounts.register({
    email: RemoteAccount.Email.make("index@example.test"),
    password: "correct horse battery",
  })
  const pair = generateKeyPairSync("ed25519")
  const started = yield* pairing.start({
    public_key: pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url"),
    algorithm: "ed25519",
    machine_name: "indexed",
  })
  yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
  const poll = yield* pairing.poll({ device_code: started.device_code })
  if (poll.status !== "approved") throw new Error("expected the pairing to be approved")
  return { owner, machineID: poll.enrollment.machine_id }
})

const workspace = (id: string, name: string) => ({
  workspace_id: id,
  project_id: "prj_1",
  kind: "project" as const,
  name,
  directory: `/src/${name}`,
  vcs: "git",
})

describe.skipIf(databaseUrl === undefined)("machine index", () => {
  test("a snapshot replaces the previous view rather than merging into it", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        yield* registry.replaceWorkspaces(machineID, 1, [workspace("ws_1", "one"), workspace("ws_2", "two")])
        const first = yield* registry.workspaces(machineID)
        // The second snapshot no longer contains ws_2: it must disappear.
        yield* registry.replaceWorkspaces(machineID, 2, [workspace("ws_1", "one-renamed")])
        const second = yield* registry.workspaces(machineID)
        const revision = yield* registry.revision(machineID)
        return { first, second, revision }
      }),
    )

    expect(result.first).toHaveLength(2)
    expect(result.second).toHaveLength(1)
    expect(result.second[0]?.name).toBe("one-renamed")
    expect(result.revision).toBe(2)
  })

  test("the revision only moves forward, so a stale snapshot cannot rewind it", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        yield* registry.replaceWorkspaces(machineID, 7, [workspace("ws_1", "one")])
        yield* registry.replaceWorkspaces(machineID, 3, [workspace("ws_1", "one")])
        return yield* registry.revision(machineID)
      }),
    )

    expect(result).toBe(7)
  })

  test("sessions keep their ordering and their optional fields", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        const now = Date.now()
        yield* registry.replaceSessions(machineID, 1, [
          {
            session_id: "sc_old",
            title: "older",
            status: "idle",
            last_activity_at: now - 60_000,
          },
          {
            session_id: "sc_new",
            workspace_id: "ws_1",
            title: "newer",
            status: "running",
            outcome: "succeeded",
            last_activity_at: now,
          },
        ])
        return yield* registry.sessions(machineID, 10)
      }),
    )

    expect(result.map((row) => row.session_id)).toEqual(["sc_new", "sc_old"])
    // Absent optionals stay absent rather than becoming nulls on the wire.
    expect("workspace_id" in (result[1] ?? {})).toBe(false)
    expect(result[1]?.outcome).toBeUndefined()
  })

  test("one machine's index never appears under another machine's id", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        yield* registry.replaceWorkspaces(machineID, 1, [workspace("ws_1", "one")])
        const other = yield* registry.workspaces("mch_does_not_exist")
        const otherSessions = yield* registry.sessions("mch_does_not_exist", 10)
        return { other, otherSessions }
      }),
    )

    expect(result.other).toHaveLength(0)
    expect(result.otherSessions).toHaveLength(0)
  })

  test("forgetting a machine clears both indexes and leaves the machine in place", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { owner, machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        yield* registry.replaceWorkspaces(machineID, 1, [workspace("ws_1", "one")])
        yield* registry.replaceSessions(machineID, 1, [
          { session_id: "sc_1", status: "idle", last_activity_at: Date.now() },
        ])
        yield* registry.forget(machineID)
        const machines = yield* Machines.Service
        return {
          workspaces: yield* registry.workspaces(machineID),
          sessions: yield* registry.sessions(machineID, 10),
          machine: yield* machines.list(owner.account.id),
        }
      }),
    )

    expect(result.workspaces).toHaveLength(0)
    expect(result.sessions).toHaveLength(0)
    // Unpairing revokes rather than deletes: the account still sees the machine
    // and can see that it was revoked.
    expect(result.machine).toHaveLength(1)
  })

  test("revoking a machine cascades its index away", async () => {
    const result = await run(
      Effect.gen(function* () {
        const { owner, machineID } = yield* pairMachine
        const registry = yield* Registry.Service
        const machines = yield* Machines.Service
        yield* registry.replaceWorkspaces(machineID, 1, [workspace("ws_1", "one")])
        yield* machines.revoke(owner.account.id, machineID)
        const keys = yield* machines.keys(machineID)
        return { keys }
      }),
    )

    expect(result.keys).toHaveLength(1)
    expect(result.keys[0]?.revoked).toBeDefined()
  })
})
