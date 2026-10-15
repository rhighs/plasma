import { RemoteFrame } from "@supercode/schema/remote-frame"
import { describe, expect, test } from "bun:test"
import { databaseUrl, openClient, pairMachine, register, request, startControlPlane, unique } from "./support"

/**
 * Credential lifecycle and live sockets.
 *
 * Revocation that leaves a stream open is not revocation. Revoking a device
 * closes the sockets that device opened, and unpairing closes every client
 * stream for that machine; both end with the revoked close code and a reason,
 * so a client can tell a revoked credential from a dropped network.
 */
const until = async (predicate: () => boolean, timeoutMs = 5_000) => {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline && !predicate()) await Bun.sleep(20)
  return predicate()
}

describe.skipIf(databaseUrl === undefined)("socket revocation", () => {
  test("revoking a device closes its client socket with the revoked code", async () => {
    const harness = await startControlPlane()
    try {
      const device = await register(harness.base, "revoke-device")
      const client = await openClient(harness.base, device.access)
      await client.settle(100)

      const listed = await request<{ data: ReadonlyArray<{ id: string }> }>(
        harness.base,
        "/api/remote/account/session",
        { access: device.access },
      )
      const sessionID = listed.body.data[0]?.id
      if (sessionID === undefined) throw new Error("the device has no login session to revoke")
      const revoked = await request(harness.base, `/api/remote/account/session/${encodeURIComponent(sessionID)}`, {
        method: "DELETE",
        access: device.access,
      })
      expect(revoked.status).toBe(204)

      expect(await until(() => client.closed() !== undefined)).toBe(true)
      expect(client.closed()?.code).toBe(RemoteFrame.closeCodes.revoked)
      expect(client.closed()?.reason).toBe("device revoked")
    } finally {
      await harness.stop()
    }
  })

  test("unpairing closes every client stream for that machine", async () => {
    const harness = await startControlPlane()
    try {
      const owner = await register(harness.base, "revoke-owner")
      const machine = await pairMachine(harness.base, { access: owner.access, name: `revoke-${unique}` })
      const client = await openClient(harness.base, owner.access)
      client.send({ t: "sub", machine_id: machine.machineID })
      await client.settle(100)

      const revoked = await request(harness.base, `/api/remote/machine/${encodeURIComponent(machine.machineID)}`, {
        method: "DELETE",
        access: owner.access,
      })
      expect(revoked.status).toBe(204)

      expect(await until(() => client.closed() !== undefined)).toBe(true)
      expect(client.closed()?.code).toBe(RemoteFrame.closeCodes.revoked)
      expect(client.closed()?.reason).toBe("machine unpaired")
      await machine.stop()
    } finally {
      await harness.stop()
    }
  })
})
