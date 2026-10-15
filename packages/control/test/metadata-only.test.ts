import { Relay } from "@supercode/control/relay"
import { ContentPolicy } from "@supercode/control/security/content"
import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import {
  databaseUrl,
  openClient,
  pairMachine,
  register,
  request,
  setMetadataOnly,
  startControlPlane,
  unique,
  type Account,
  type ClientFixture,
  type MachineFixture,
} from "./support"

/**
 * The metadata-only switch.
 *
 * With the switch on, the control plane still routes and still sees metadata,
 * but it refuses to relay the methods whose payloads are the work itself. The
 * refusal is a policy answer with its own code — not an empty transcript a
 * client could mistake for a session with nothing in it, and not a machine
 * that appears to be broken.
 *
 * The matrix is generated from the content-bearing set and the relay
 * allowlist, so a method that changes side of that line changes test
 * expectations rather than silently escaping them.
 */
describe.skipIf(databaseUrl === undefined)("metadata-only machines", () => {
  let harness: Awaited<ReturnType<typeof startControlPlane>>
  let owner: Account
  let machine: MachineFixture
  let client: ClientFixture

  beforeAll(async () => {
    harness = await startControlPlane()
    owner = await register(harness.base, "meta-owner")
    machine = await pairMachine(harness.base, { access: owner.access, name: `meta-${unique}` })
    client = await openClient(harness.base, owner.access)
  })

  afterAll(async () => {
    client?.close()
    await machine?.stop()
    await harness?.stop()
  })

  test("the content policy is a subset of the relay allowlist", () => {
    const unrelayable = [...ContentPolicy.contentBearingMethods]
      .filter((method) => !Relay.allowedMethods.has(method))
      .sort()
    expect(unrelayable).toEqual([])
  })

  test("with the switch off, a content-bearing method relays like any other", async () => {
    client.send({
      t: "req",
      id: "before_prompt",
      method: "session.prompt",
      params: { machine_id: machine.machineID, sessionID: "sc_probe", text: "before the switch" },
    })
    const answer = await client.waitFor((frame) => frame.id === "before_prompt")
    expect(answer.ok).toBe(true)
  })

  test("the read API reports the restriction on the machine record", async () => {
    await setMetadataOnly(machine.machineID, true)
    const read = await request<{ metadata_only: boolean }>(
      harness.base,
      `/api/remote/machine/${encodeURIComponent(machine.machineID)}`,
      { access: owner.access },
    )
    expect(read.status).toBe(200)
    expect(read.body.metadata_only).toBe(true)
  })

  for (const method of [...ContentPolicy.contentBearingMethods].sort()) {
    test(`with the switch on, ${method} is refused with the policy code and never reaches the machine`, async () => {
      const marker = `meta-refused:${method}`
      const before = machine.requests.length
      client.send({
        t: "req",
        id: marker,
        method,
        params: { machine_id: machine.machineID, sessionID: "sc_probe", probe: marker },
      })
      const answer = await client.waitFor((frame) => frame.id === marker)

      expect(answer.ok).toBe(false)
      expect(answer.error?.code).toBe(ContentPolicy.metadataOnlyCode)
      expect(machine.requests.length).toBe(before)
    })
  }

  for (const method of [...Relay.allowedMethods].sort()) {
    if (ContentPolicy.contentBearingMethods.has(method)) continue
    test(`with the switch on, ${method} still relays`, async () => {
      const marker = `meta-allowed:${method}`
      client.send({
        t: "req",
        id: marker,
        method,
        params: { machine_id: machine.machineID, probe: marker },
      })
      const answer = await client.waitFor((frame) => frame.id === marker)

      expect(answer.ok).toBe(true)
      expect(machine.requests.some((relayed) => relayed.method === method)).toBe(true)
    })
  }

  test("turning the switch back off restores relaying", async () => {
    await setMetadataOnly(machine.machineID, false)
    client.send({
      t: "req",
      id: "after_prompt",
      method: "session.prompt",
      params: { machine_id: machine.machineID, sessionID: "sc_probe", text: "after the switch" },
    })
    const answer = await client.waitFor((frame) => frame.id === "after_prompt")
    expect(answer.ok).toBe(true)
  })
})
