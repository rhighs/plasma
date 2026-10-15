import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import {
  databaseUrl,
  openClient,
  pairMachine,
  register,
  request,
  startControlPlane,
  unique,
  withDatabase,
  type Account,
  type ClientFixture,
  type MachineFixture,
} from "./support"

/**
 * The audit trail.
 *
 * Two families of event: a credential lifecycle (pairing, revoking a machine,
 * revoking a device) and every relayed command a client sends. Each row names
 * the actor, the action, the target and the result — and the interface that
 * writes rows has no payload parameter, which is what keeps content out of the
 * table rather than every call site remembering to trim it.
 */

interface AuditRow {
  readonly account_id: string | null
  readonly machine_id: string | null
  readonly actor: string
  readonly action: string
  readonly target: string | null
  readonly result: string
}

const rowsFor = (filter: { action: string; target?: string; accountID?: string; machineID?: string }) =>
  withDatabase(
    (db) =>
      db.sql`
        SELECT account_id, machine_id, actor, action, target, result FROM audit_event
        WHERE action = ${filter.action}
          AND (${filter.target ?? null}::text IS NULL OR target = ${filter.target ?? null})
          AND (${filter.accountID ?? null}::text IS NULL OR account_id = ${filter.accountID ?? null})
          AND (${filter.machineID ?? null}::text IS NULL OR machine_id = ${filter.machineID ?? null})
        ORDER BY created_at DESC
      ` as Promise<ReadonlyArray<AuditRow>>,
  )

describe.skipIf(databaseUrl === undefined)("audit trail", () => {
  let harness: Awaited<ReturnType<typeof startControlPlane>>
  let owner: Account
  let stranger: Account
  let machine: MachineFixture
  let ownerClient: ClientFixture
  let strangerClient: ClientFixture

  beforeAll(async () => {
    harness = await startControlPlane()
    owner = await register(harness.base, "audit-owner")
    stranger = await register(harness.base, "audit-stranger")
    machine = await pairMachine(harness.base, { access: owner.access, name: `audit-${unique}` })
    ownerClient = await openClient(harness.base, owner.access)
    strangerClient = await openClient(harness.base, stranger.access)
  })

  afterAll(async () => {
    ownerClient?.close()
    strangerClient?.close()
    await machine?.stop()
    await harness?.stop()
  })

  test("pairing writes a machine.pair row for the approving account", async () => {
    const rows = await rowsFor({ action: "machine.pair", machineID: machine.machineID })
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({
      account_id: owner.id,
      machine_id: machine.machineID,
      actor: "account",
      action: "machine.pair",
      target: machine.machineID,
      result: "ok",
    })
  })

  test("an authorized relayed command writes exactly one row, with no payload", async () => {
    const marker = `AUDIT-PAYLOAD-${unique}`
    const before = await rowsFor({ action: "session.prompt", accountID: owner.id, machineID: machine.machineID })
    ownerClient.send({
      t: "req",
      id: "audit_prompt",
      method: "session.prompt",
      params: { machine_id: machine.machineID, sessionID: "sc_audit", text: marker },
    })
    const answer = await ownerClient.waitFor((frame) => frame.id === "audit_prompt")
    expect(answer.ok).toBe(true)
    const after = await rowsFor({ action: "session.prompt", accountID: owner.id, machineID: machine.machineID })

    expect(after.length - before.length).toBe(1)
    expect(after[0]).toMatchObject({
      account_id: owner.id,
      machine_id: machine.machineID,
      actor: "client",
      action: "session.prompt",
      target: "sc_audit",
      result: "ok",
    })
    // The command's text is nowhere in the table: the row records that a
    // prompt happened, never what it said.
    const serialized = JSON.stringify(after[0])
    expect(serialized).not.toContain(marker)
  })

  test("another account's probe is recorded as not-found, naming the target", async () => {
    const before = await rowsFor({
      action: "session.list",
      accountID: stranger.id,
      machineID: machine.machineID,
    })
    strangerClient.send({
      t: "req",
      id: "audit_probe",
      method: "session.list",
      params: { machine_id: machine.machineID },
    })
    const answer = await strangerClient.waitFor((frame) => frame.id === "audit_probe")
    expect(answer.error?.code).toBe("machine_not_found")
    const after = await rowsFor({ action: "session.list", accountID: stranger.id, machineID: machine.machineID })

    expect(after.length - before.length).toBe(1)
    expect(after[0]).toMatchObject({
      account_id: stranger.id,
      machine_id: machine.machineID,
      actor: "client",
      action: "session.list",
      target: machine.machineID,
      result: "machine_not_found",
    })
  })

  test("a refusal by the allowlist is an audit fact too", async () => {
    const before = await rowsFor({ action: "fs.write", accountID: owner.id, machineID: machine.machineID })
    ownerClient.send({
      t: "req",
      id: "audit_denied",
      method: "fs.write",
      params: { machine_id: machine.machineID, path: "/etc/passwd" },
    })
    const answer = await ownerClient.waitFor((frame) => frame.id === "audit_denied")
    expect(answer.error?.code).toBe("method_not_allowed")
    const after = await rowsFor({ action: "fs.write", accountID: owner.id, machineID: machine.machineID })

    expect(after.length - before.length).toBe(1)
    expect(after[0]).toMatchObject({ actor: "client", action: "fs.write", result: "method_not_allowed" })
  })

  test("revoking a login session writes a credential-lifecycle row", async () => {
    const device = await register(harness.base, "audit-device")
    const listed = await request<{ data: ReadonlyArray<{ id: string }> }>(harness.base, "/api/remote/account/session", {
      access: device.access,
    })
    const sessionID = listed.body.data[0]?.id
    if (sessionID === undefined) throw new Error("the device has no login session to revoke")

    const revoked = await request(harness.base, `/api/remote/account/session/${encodeURIComponent(sessionID)}`, {
      method: "DELETE",
      access: device.access,
    })
    expect(revoked.status).toBe(204)
    // The revoke is what invalidates the credential; the row records it.
    const denied = await request(harness.base, "/api/remote/account/me", { access: device.access })
    expect(denied.status).toBe(401)

    const rows = await rowsFor({ action: "login_session.revoke", target: sessionID, accountID: device.id })
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({ actor: "account", target: sessionID, result: "ok" })
  })

  test("revoking a machine writes a credential-lifecycle row", async () => {
    const revoked = await request(harness.base, `/api/remote/machine/${encodeURIComponent(machine.machineID)}`, {
      method: "DELETE",
      access: owner.access,
    })
    expect(revoked.status).toBe(204)
    const rows = await rowsFor({ action: "machine.revoke", machineID: machine.machineID, accountID: owner.id })
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({
      actor: "account",
      target: machine.machineID,
      result: "ok",
    })
  })
})
