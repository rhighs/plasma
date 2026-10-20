import { Accounts } from "@supercode/control/accounts"
import { Dag } from "@supercode/control/dag"
import { Database } from "@supercode/control/db"
import { Machines } from "@supercode/control/machines"
import { Pairing } from "@supercode/control/pairing"
import { makeAppLayer } from "@supercode/control/server"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { describe, expect, test } from "bun:test"
import { Effect, Layer } from "effect"
import { generateKeyPairSync } from "node:crypto"
import { accountEmail, databaseUrl, settings } from "./support"

type Services = Accounts.Service | Pairing.Service | Machines.Service | Dag.Service | Database.Service

const run = <A, E>(use: Effect.Effect<A, E, Services>) =>
  Effect.runPromise(
    Effect.gen(function* () {
      const db = yield* Database.Service
      yield* db.migrate
      return yield* use
    }).pipe(Effect.provide(Layer.provideMerge(Dag.layer, makeAppLayer(settings)))),
  )

let counter = 0
const rid = () => `run_${Date.now().toString(36)}_${(counter += 1)}`

const setup = Effect.gen(function* () {
  const accounts = yield* Accounts.Service
  const pairing = yield* Pairing.Service
  const owner = yield* accounts.register({
    email: RemoteAccount.Email.make(accountEmail(`dag${(counter += 1)}`)),
    password: "correct horse battery",
  })
  const pair = generateKeyPairSync("ed25519")
  const started = yield* pairing.start({
    public_key: pair.publicKey.export({ format: "der", type: "spki" }).toString("base64url"),
    algorithm: "ed25519",
    machine_name: "dag-host",
  })
  yield* pairing.approve(owner.account.id, { user_code: started.user_code, approve: true })
  const poll = yield* pairing.poll({ device_code: started.device_code })
  if (poll.status !== "approved") throw new Error("expected the pairing to be approved")
  return { accountID: owner.account.id as string, machineID: poll.enrollment.machine_id as string }
})

const chain = [
  { id: "a", deps: [] },
  { id: "b", deps: ["a"] },
  { id: "c", deps: ["a", "b"] },
]

describe.skipIf(databaseUrl === undefined)("run dag on one host", () => {
  test("admission follows the dependency closure and is fenced per node", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        const early = yield* dag.admit({ runID, machineID, nodeID: "b" })
        const first = yield* dag.admit({ runID, machineID, nodeID: "a" })
        const again = yield* dag.admit({ runID, machineID, nodeID: "a" })
        const stillEarly = yield* dag.admit({ runID, machineID, nodeID: "b" })
        const wrongFence = yield* dag.report({ runID, machineID, nodeID: "a", fence: 9, state: "succeeded" })
        const done = yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "succeeded" })
        const ready = yield* dag.ready(accountID, runID)
        const late = yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "failed" })
        const b = yield* dag.admit({ runID, machineID, nodeID: "b" })
        yield* dag.report({ runID, machineID, nodeID: "b", fence: 1, state: "succeeded" })
        yield* dag.admit({ runID, machineID, nodeID: "c" })
        yield* dag.report({ runID, machineID, nodeID: "c", fence: 1, state: "succeeded" })
        const view = yield* dag.get(accountID, runID)
        return { early, first, again, stillEarly, wrongFence, done, ready, late, b, view }
      }),
    )
    expect(out.early).toEqual({ outcome: "blocked", reason: "deps_pending" })
    expect(out.first.outcome).toBe("admitted")
    expect(out.again).toEqual({ outcome: "duplicate", fence: 1, state: "admitted" })
    expect(out.stillEarly).toEqual({ outcome: "blocked", reason: "deps_pending" })
    expect(out.wrongFence).toEqual({ outcome: "stale_fence" })
    expect(out.done.outcome).toBe("applied")
    expect(out.ready).toEqual(["b"])
    expect(out.late).toEqual({ outcome: "ignored" })
    expect(out.b.outcome).toBe("admitted")
    expect(out.view.status).toBe("succeeded")
    expect(out.view.nodes.map((n) => n.state)).toEqual(["succeeded", "succeeded", "succeeded"])
  })

  test("concurrent admissions of one node admit exactly once", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        return yield* Effect.all(
          Array.from({ length: 8 }, () => dag.admit({ runID, machineID, nodeID: "a" })),
          { concurrency: "unbounded" },
        )
      }),
    )
    expect(out.filter((r) => r.outcome === "admitted")).toHaveLength(1)
    expect(out.filter((r) => r.outcome === "duplicate")).toHaveLength(7)
  })

  test("a failed node skips its dependents and fails the run", async () => {
    const view = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "failed" })
        return yield* dag.get(accountID, runID)
      }),
    )
    expect(view.status).toBe("failed")
    expect(view.nodes.map((n) => n.state)).toEqual(["failed", "skipped", "skipped"])
  })

  test("create validates the graph, scopes the machine and is idempotent", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const mine = yield* setup
        const other = yield* setup
        const bad = (nodes: ReadonlyArray<Dag.NodeSpec>) =>
          dag.create({ ...mine, runID: rid(), nodes }).pipe(
            Effect.flip,
            Effect.map((e) => e.code),
          )
        const cycle = yield* bad([
          { id: "a", deps: ["b"] },
          { id: "b", deps: ["a"] },
        ])
        const dangling = yield* bad([{ id: "a", deps: ["z"] }])
        const dup = yield* bad([
          { id: "a", deps: [] },
          { id: "a", deps: [] },
        ])
        const foreign = yield* dag
          .create({ accountID: mine.accountID, machineID: other.machineID, runID: rid(), nodes: chain })
          .pipe(Effect.flip)
        const runID = rid()
        const one = yield* dag.create({ ...mine, runID, nodes: chain })
        const two = yield* dag.create({ ...mine, runID, nodes: [...chain].reverse() })
        const differs = yield* dag.create({ ...mine, runID, nodes: [{ id: "a", deps: [] }] }).pipe(Effect.flip)
        const hidden = yield* dag.get(other.accountID, runID).pipe(Effect.flip)
        return { cycle, dangling, dup, foreign: foreign.code, one, two, differs: differs.code, hidden: hidden.code }
      }),
    )
    expect(out.cycle).toBe("invalid_graph")
    expect(out.dangling).toBe("invalid_graph")
    expect(out.dup).toBe("invalid_graph")
    expect(out.foreign).toBe("machine_not_found")
    expect(out.two).toEqual(out.one)
    expect(out.differs).toBe("run_conflict")
    expect(out.hidden).toBe("run_not_found")
  })

  test("cancellation fences admission and waits for the host to acknowledge", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        const stale = yield* dag.cancel({ accountID, runID, ifRevision: 0 }).pipe(Effect.flip)
        const cancelled = yield* dag.cancel({ accountID, runID })
        const repeated = yield* dag.cancel({ accountID, runID })
        const fenced = yield* dag.admit({ runID, machineID, nodeID: "b" })
        const ack = yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "cancelled" })
        const view = yield* dag.get(accountID, runID)
        const after = yield* dag.cancel({ accountID, runID })
        return { stale: stale.code, cancelled, repeated, fenced, ack, view, after }
      }),
    )
    expect(out.stale).toBe("revision_conflict")
    expect(out.cancelled.run.status).toBe("cancelling")
    expect(out.cancelled.interrupt).toEqual([{ run_id: out.cancelled.run.id, node_id: "a", fence: 1 }])
    expect(out.cancelled.run.nodes.map((n) => n.state)).toEqual(["admitted", "cancelled", "cancelled"])
    expect(out.repeated.interrupt).toHaveLength(1)
    expect(out.fenced).toEqual({ outcome: "blocked", reason: "node_terminal" })
    expect(out.ack.outcome).toBe("applied")
    expect(out.view.status).toBe("cancelled")
    expect(out.after.interrupt).toEqual([])
  })

  test("a node finishing after cancellation keeps its real outcome and starts nothing", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        yield* dag.cancel({ accountID, runID })
        yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "succeeded" })
        return { view: yield* dag.get(accountID, runID), ready: yield* dag.ready(accountID, runID) }
      }),
    )
    expect(out.view.status).toBe("cancelled")
    expect(out.view.nodes.map((n) => n.state)).toEqual(["succeeded", "cancelled", "cancelled"])
    expect(out.ready).toEqual([])
  })

  test("a revoked machine is refused for admission, reports, resync and new runs", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const machines = yield* Machines.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        yield* machines.revoke(accountID, RemoteMachine.ID.make(machineID))
        const admit = yield* dag.admit({ runID, machineID, nodeID: "a" })
        const report = yield* dag.report({ runID, machineID, nodeID: "a", fence: 1, state: "succeeded" })
        const resync = yield* dag.resync({ machineID, generation: 0, reports: [] }).pipe(Effect.flip)
        const recreate = yield* dag.create({ accountID, machineID, runID: rid(), nodes: chain }).pipe(Effect.flip)
        return { admit, report, resync: resync.code, recreate: recreate.code }
      }),
    )
    expect(out.admit).toEqual({ outcome: "blocked", reason: "machine_revoked" })
    expect(out.report).toEqual({ outcome: "rejected", reason: "machine_revoked" })
    expect(out.resync).toBe("machine_not_found")
    expect(out.recreate).toBe("machine_not_found")
  })

  test("a run created under an older generation cannot admit", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const db = yield* Database.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* Effect.promise(() => db.sql`UPDATE machine SET generation = generation + 1 WHERE id = ${machineID}`)
        const admit = yield* dag.admit({ runID, machineID, nodeID: "a" })
        const resync = yield* dag.resync({ machineID, generation: 0, reports: [] }).pipe(Effect.flip)
        return { admit, resync: resync.code }
      }),
    )
    expect(out.admit).toEqual({ outcome: "blocked", reason: "stale_generation" })
    expect(out.resync).toBe("stale_generation")
  })

  test("reconnect resync applies host truth, never retries and never resurrects", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({
          accountID,
          machineID,
          runID,
          nodes: [
            { id: "a", deps: [] },
            { id: "b", deps: [] },
            { id: "c", deps: ["a"] },
            { id: "d", deps: ["b"] },
          ],
        })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        yield* dag.admit({ runID, machineID, nodeID: "b" })
        const first = yield* dag.resync({
          machineID,
          generation: 0,
          reports: [
            { run_id: runID, node_id: "a", fence: 1, state: "succeeded" },
            { run_id: runID, node_id: "ghost", fence: 1, state: "running" },
          ],
        })
        const view = yield* dag.get(accountID, runID)
        const ready = yield* dag.ready(accountID, runID)
        const replay = yield* dag.resync({
          machineID,
          generation: 0,
          reports: [{ run_id: runID, node_id: "a", fence: 1, state: "succeeded" }],
        })
        const readmit = yield* dag.admit({ runID, machineID, nodeID: "b" })
        return { first, view, ready, replay, readmit }
      }),
    )
    expect(out.first.applied).toBe(1)
    expect(out.first.lost.map((l) => l.node_id)).toEqual(["b"])
    expect(out.first.stale.map((s) => s.node_id)).toEqual(["ghost"])
    expect(out.view.nodes.map((n) => n.state)).toEqual(["succeeded", "lost", "pending", "skipped"])
    expect(out.view.status).toBe("running")
    expect(out.ready).toEqual(["c"])
    expect(out.replay.applied).toBe(0)
    expect(out.replay.lost).toEqual([])
    expect(out.readmit).toEqual({ outcome: "blocked", reason: "node_terminal" })
  })

  test("resync tells the host to stop work that control already cancelled", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const { accountID, machineID } = yield* setup
        const runID = rid()
        yield* dag.create({ accountID, machineID, runID, nodes: chain })
        yield* dag.admit({ runID, machineID, nodeID: "a" })
        yield* dag.cancel({ accountID, runID })
        const synced = yield* dag.resync({
          machineID,
          generation: 0,
          reports: [{ run_id: runID, node_id: "a", fence: 1, state: "running" }],
        })
        const stale = yield* dag.resync({
          machineID,
          generation: 0,
          reports: [{ run_id: runID, node_id: "a", fence: 7, state: "running" }],
        })
        const view = yield* dag.get(accountID, runID)
        return { synced, stale, view }
      }),
    )
    expect(out.synced.interrupt).toEqual([{ run_id: out.view.id, node_id: "a", fence: 1 }])
    expect(out.stale.stale).toEqual([{ run_id: out.view.id, node_id: "a" }])
    expect(out.stale.lost).toEqual([])
    expect(out.view.status).toBe("cancelling")
  })

  test("another machine cannot drive a run it does not host", async () => {
    const out = await run(
      Effect.gen(function* () {
        const dag = yield* Dag.Service
        const mine = yield* setup
        const other = yield* setup
        const runID = rid()
        yield* dag.create({ ...mine, runID, nodes: chain })
        const admit = yield* dag.admit({ runID, machineID: other.machineID, nodeID: "a" })
        const report = yield* dag.report({
          runID,
          machineID: other.machineID,
          nodeID: "a",
          fence: 1,
          state: "succeeded",
        })
        const cancel = yield* dag.cancel({ accountID: other.accountID, runID }).pipe(Effect.flip)
        return { admit, report, cancel: cancel.code }
      }),
    )
    expect(out.admit).toEqual({ outcome: "blocked", reason: "run_not_found" })
    expect(out.report).toEqual({ outcome: "unknown" })
    expect(out.cancel).toBe("run_not_found")
  })
})
