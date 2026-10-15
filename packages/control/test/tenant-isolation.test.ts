import { Relay } from "@supercode/control/relay"
import { RemoteApi } from "@supercode/protocol/remote/api"
import { HttpApi } from "effect/unstable/httpapi"
import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import {
  databaseUrl,
  openClient,
  pairMachine,
  register,
  request,
  startControlPlane,
  unique,
  type Account,
  type ClientFixture,
  type MachineFixture,
} from "./support"

/**
 * The tenancy matrix.
 *
 * The control plane's promise is that another account's machine is
 * indistinguishable from one that does not exist — not an empty list, not a
 * forbidden. That promise has to hold for every relayed method and every
 * account-scoped read, so the matrix is generated from the relay allowlist and
 * from the machine group's own endpoint list rather than from a hand-written
 * list of things someone remembered to check. A new relayed method without a
 * probe, or a new machine endpoint without a case, fails the coverage tests
 * loudly.
 */

/**
 * One probe per relayed method, keyed by the method name. The params are what
 * a real client would send (minus `machine_id`, which the harness adds); they
 * exist so a method whose handler validates its input still takes the
 * ownership branch the matrix is about.
 */
const probes: Record<string, Readonly<Record<string, unknown>>> = {
  "session.list": {},
  "session.get": { sessionID: "sc_probe" },
  "session.create": { directory: "/tmp/probe" },
  "session.prompt": { sessionID: "sc_probe", text: "probe" },
  "session.active": {},
  "session.messages": { sessionID: "sc_probe" },
  "session.interrupt": { sessionID: "sc_probe" },
  "session.diff": { sessionID: "sc_probe" },
  "session.inbox.list": { sessionID: "sc_probe" },
  "session.inbox.cancel": { sessionID: "sc_probe", item_id: "inb_probe" },
  "session.permission.list": { sessionID: "sc_probe" },
  "session.permission.reply": { sessionID: "sc_probe", request_id: "req_probe", reply: "once" },
  "project.list": {},
  "location.get": { location_id: "loc_probe" },
  "worktree.list": { project_id: "prj_probe" },
  "task.list": { sessionID: "sc_probe" },
  "workflow.list": { sessionID: "sc_probe" },
}

interface ReadCase {
  readonly endpoint: string
  readonly path: (machineID: string) => string
  readonly init: RequestInit
  /** Whether the owner side is non-destructive and safe on the shared fixture. */
  readonly destructive?: boolean
}

/**
 * Every endpoint in the `remote.machine` group that reads or names one
 * machine. `machine.list` is the odd one out — it lists the caller's own
 * machines, so the property to assert is "the other account's machine does
 * not appear" rather than not-found.
 */
const readCases: ReadonlyArray<ReadCase> = [
  {
    endpoint: "machine.get",
    path: (machineID) => `/api/remote/machine/${encodeURIComponent(machineID)}`,
    init: { method: "GET" },
  },
  {
    endpoint: "machine.rename",
    path: (machineID) => `/api/remote/machine/${encodeURIComponent(machineID)}`,
    init: { method: "PATCH", body: JSON.stringify({ name: "renamed-by-owner" }) },
  },
  {
    endpoint: "machine.workspace.list",
    path: (machineID) => `/api/remote/machine/${encodeURIComponent(machineID)}/workspace`,
    init: { method: "GET" },
  },
  {
    endpoint: "machine.session.list",
    path: (machineID) => `/api/remote/machine/${encodeURIComponent(machineID)}/session`,
    init: { method: "GET" },
  },
  {
    endpoint: "machine.revoke",
    path: (machineID) => `/api/remote/machine/${encodeURIComponent(machineID)}`,
    init: { method: "DELETE" },
    destructive: true,
  },
]

const machineEndpoints = (() => {
  const found: string[] = []
  HttpApi.reflect(RemoteApi, {
    onGroup: () => undefined,
    onEndpoint: ({ group, endpoint }) => {
      if (group.identifier === "remote.machine") found.push(endpoint.identifier)
    },
  })
  return found.sort()
})()

describe.skipIf(databaseUrl === undefined)("tenant isolation", () => {
  let harness: Awaited<ReturnType<typeof startControlPlane>>
  let owner: Account
  let stranger: Account
  let machine: MachineFixture
  let ownerClient: ClientFixture
  let strangerClient: ClientFixture

  beforeAll(async () => {
    harness = await startControlPlane()
    owner = await register(harness.base, "iso-owner")
    stranger = await register(harness.base, "iso-stranger")
    machine = await pairMachine(harness.base, { access: owner.access, name: `iso-${unique}` })
    ownerClient = await openClient(harness.base, owner.access)
    strangerClient = await openClient(harness.base, stranger.access)
  })

  afterAll(async () => {
    ownerClient?.close()
    strangerClient?.close()
    await machine?.stop()
    await harness?.stop()
  })

  test("every relayed method has a tenancy probe, and every probe names a relayed method", () => {
    const allowed = [...Relay.allowedMethods].sort()
    const missing = allowed.filter((method) => probes[method] === undefined)
    const unknown = Object.keys(probes)
      .filter((method) => !Relay.allowedMethods.has(method))
      .sort()
    expect({ missing, unknown }).toEqual({ missing: [], unknown: [] })
  })

  test("every machine endpoint has a tenancy case", () => {
    const covered = new Set([...readCases.map((readCase) => readCase.endpoint), "machine.list"])
    const missing = machineEndpoints.filter((endpoint) => !covered.has(endpoint))
    const unknown = [...covered].filter((endpoint) => !machineEndpoints.includes(endpoint)).sort()
    expect({ missing, unknown }).toEqual({ missing: [], unknown: [] })
  })

  for (const method of [...Relay.allowedMethods].sort()) {
    test(`another account cannot relay ${method}`, async () => {
      const probe = probes[method]
      if (probe === undefined) throw new Error(`No tenancy probe for relayed method ${method}; add one to the matrix.`)
      const marker = `stranger:${method}`
      strangerClient.send({
        t: "req",
        id: marker,
        method,
        params: { machine_id: machine.machineID, ...probe, probe: marker },
      })
      const answer = await strangerClient.waitFor((frame) => frame.id === marker)

      // Not-found, not forbidden and not an empty list: existence is not
      // leaked, and the failure is about ownership rather than the method.
      expect(answer.ok).toBe(false)
      expect(answer.error?.code).toBe("machine_not_found")
      // The request never reached the machine, so no local policy was consulted
      // and no local state changed.
      expect(machine.requests.some((relayed) => relayed.method === method && relayed.params["probe"] === marker)).toBe(
        false,
      )
    })

    test(`the owner can relay ${method}`, async () => {
      const probe = probes[method]
      if (probe === undefined) throw new Error(`No tenancy probe for relayed method ${method}; add one to the matrix.`)
      const marker = `owner:${method}`
      ownerClient.send({
        t: "req",
        id: marker,
        method,
        params: { machine_id: machine.machineID, ...probe, probe: marker },
      })
      const answer = await ownerClient.waitFor((frame) => frame.id === marker)

      // The negative case is only meaningful if the positive one works: the
      // same request, from the owning account, reaches the machine.
      expect(answer.ok).toBe(true)
      expect(
        machine.requests.some((relayed) => relayed.method === method && relayed.params["probe"] === marker),
      ).toBe(true)
    })
  }

  test("another account's subscription is not honoured and asks the machine for nothing", async () => {
    const before = machine.requests.length
    strangerClient.send({
      t: "sub",
      machine_id: machine.machineID,
      session_id: "sc_probe",
      anchor: "msg_probe",
    })
    await strangerClient.settle(250)

    expect(strangerClient.frames.filter((frame) => frame.t === "evt")).toEqual([])
    expect(machine.requests.length).toBe(before)
  })

  for (const readCase of readCases) {
    test(`another account's machine reads as not-found through ${readCase.endpoint}`, async () => {
      const answer = await request(harness.base, readCase.path(machine.machineID), {
        ...readCase.init,
        access: stranger.access,
      })
      expect(answer.status).toBe(404)
    })

    if (readCase.destructive !== true) {
      test(`the owner can call ${readCase.endpoint}`, async () => {
        const answer = await request(harness.base, readCase.path(machine.machineID), {
          ...readCase.init,
          access: owner.access,
        })
        expect(answer.status).toBe(200)
      })
    }
  }

  test("a machine list is scoped to its account rather than filtered after the fact", async () => {
    const mine = await request<{ data: ReadonlyArray<{ id: string }> }>(harness.base, "/api/remote/machine", {
      access: owner.access,
    })
    const theirs = await request<{ data: ReadonlyArray<{ id: string }> }>(harness.base, "/api/remote/machine", {
      access: stranger.access,
    })
    expect(mine.body.data.some((entry) => entry.id === machine.machineID)).toBe(true)
    expect(theirs.body.data.some((entry) => entry.id === machine.machineID)).toBe(false)
  })

  test("the owner can revoke their own machine", async () => {
    const disposable = await pairMachine(harness.base, { access: owner.access, name: `iso-disposable-${unique}` })
    const answer = await request(harness.base, `/api/remote/machine/${encodeURIComponent(disposable.machineID)}`, {
      method: "DELETE",
      access: owner.access,
    })
    expect(answer.status).toBe(204)
    await disposable.stop()
  })
})
