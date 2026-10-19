export * as Dag from "./dag.js"

import type { TransactionSQL } from "bun"
import { Context, Effect, Layer, Schema } from "effect"
import { Database, ms } from "./db.js"

export const errorCodes = [
  "invalid_graph",
  "machine_not_found",
  "run_not_found",
  "run_conflict",
  "revision_conflict",
  "stale_generation",
] as const

export class DagError extends Schema.TaggedError<DagError>()("ControlDagError", {
  code: Schema.Literals(errorCodes),
  message: Schema.String,
}) {}

export type NodeState = "pending" | "admitted" | "running" | "succeeded" | "failed" | "cancelled" | "skipped" | "lost"
export type RunStatus = "running" | "cancelling" | "cancelled" | "succeeded" | "failed"
export type Reported = "running" | "succeeded" | "failed" | "cancelled"

export interface NodeSpec {
  readonly id: string
  readonly deps: ReadonlyArray<string>
}

export interface NodeView {
  readonly id: string
  readonly deps: ReadonlyArray<string>
  readonly state: NodeState
  readonly fence: number
}

export interface RunView {
  readonly id: string
  readonly machine_id: string
  readonly generation: number
  readonly revision: number
  readonly status: RunStatus
  readonly nodes: ReadonlyArray<NodeView>
}

export type BlockReason =
  | "machine_revoked"
  | "stale_generation"
  | "run_not_found"
  | "node_not_found"
  | "run_closed"
  | "node_terminal"
  | "deps_pending"

export type Admission =
  | { readonly outcome: "admitted"; readonly fence: number; readonly revision: number }
  | { readonly outcome: "duplicate"; readonly fence: number; readonly state: NodeState }
  | { readonly outcome: "blocked"; readonly reason: BlockReason }

export type ReportOutcome =
  | { readonly outcome: "applied"; readonly revision: number }
  | { readonly outcome: "ignored" }
  | { readonly outcome: "stale_fence" }
  | { readonly outcome: "unknown" }
  | { readonly outcome: "rejected"; readonly reason: "machine_revoked" | "stale_generation" }

export interface Interrupt {
  readonly run_id: string
  readonly node_id: string
  readonly fence: number
}

export interface Cancellation {
  readonly run: RunView
  readonly interrupt: ReadonlyArray<Interrupt>
}

export interface NodeReport {
  readonly run_id: string
  readonly node_id: string
  readonly fence: number
  readonly state: Reported
}

export interface Resync {
  readonly applied: number
  readonly stale: ReadonlyArray<{ readonly run_id: string; readonly node_id: string }>
  readonly lost: ReadonlyArray<{ readonly run_id: string; readonly node_id: string }>
  readonly interrupt: ReadonlyArray<Interrupt>
}

export interface Interface {
  readonly create: (input: {
    readonly accountID: string
    readonly machineID: string
    readonly runID: string
    readonly nodes: ReadonlyArray<NodeSpec>
  }) => Effect.Effect<RunView, DagError>
  readonly get: (accountID: string, runID: string) => Effect.Effect<RunView, DagError>
  readonly ready: (accountID: string, runID: string) => Effect.Effect<ReadonlyArray<string>, DagError>
  readonly admit: (input: {
    readonly runID: string
    readonly machineID: string
    readonly nodeID: string
  }) => Effect.Effect<Admission>
  readonly report: (input: {
    readonly runID: string
    readonly machineID: string
    readonly nodeID: string
    readonly fence: number
    readonly state: Reported
  }) => Effect.Effect<ReportOutcome>
  readonly cancel: (input: {
    readonly accountID: string
    readonly runID: string
    readonly ifRevision?: number
  }) => Effect.Effect<Cancellation, DagError>
  readonly resync: (input: {
    readonly machineID: string
    readonly generation: number
    readonly reports: ReadonlyArray<NodeReport>
  }) => Effect.Effect<Resync, DagError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Dag") {}

interface RunRow {
  readonly id: string
  readonly account_id: string
  readonly machine_id: string
  readonly generation: number
  readonly revision: unknown
  readonly status: RunStatus
}

interface NodeRow {
  readonly run_id: string
  readonly node_id: string
  readonly deps: ReadonlyArray<string>
  readonly state: NodeState
  readonly fence: number
}

interface MachineGate {
  readonly generation: number
  readonly revoked_at: unknown
}

const terminal: ReadonlySet<NodeState> = new Set(["succeeded", "failed", "cancelled", "skipped", "lost"])
const inFlight: ReadonlySet<NodeState> = new Set(["admitted", "running"])
const broken: ReadonlySet<NodeState> = new Set(["failed", "cancelled", "skipped", "lost"])

const fail = (code: (typeof errorCodes)[number], message: string) => new DagError({ code, message })

export function validate(nodes: ReadonlyArray<NodeSpec>) {
  if (nodes.length === 0) return "a run needs at least one node"
  const ids = new Set(nodes.map((n) => n.id))
  if (ids.size !== nodes.length) return "node ids must be unique"
  if (nodes.some((n) => n.id === "")) return "node ids must not be empty"
  const missing = nodes.find((n) => n.deps.some((d) => !ids.has(d)))
  if (missing !== undefined) return `node ${missing.id} depends on a node outside the run`
  const left = new Map(nodes.map((n) => [n.id, new Set(n.deps)]))
  if (nodes.some((n) => n.deps.includes(n.id))) return "a node cannot depend on itself"
  const queue = nodes.filter((n) => n.deps.length === 0).map((n) => n.id)
  const seen = new Set<string>()
  while (queue.length > 0) {
    const cur = queue.shift() as string
    seen.add(cur)
    for (const [id, deps] of left) {
      if (!deps.delete(cur) || deps.size > 0 || seen.has(id) || queue.includes(id)) continue
      queue.push(id)
    }
  }
  if (seen.size !== nodes.length) return "the dependency graph has a cycle"
  return undefined
}

const same = (a: ReadonlyArray<NodeSpec>, b: ReadonlyArray<NodeSpec>) => {
  const norm = (ns: ReadonlyArray<NodeSpec>) =>
    JSON.stringify(ns.map((n) => [n.id, [...n.deps].sort()] as const).sort((x, y) => (x[0] < y[0] ? -1 : 1)))
  return norm(a) === norm(b)
}

export function make(): Effect.Effect<Interface, never, Database.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service

    type Tx = TransactionSQL

    class Raised extends Error {
      constructor(readonly error: DagError) {
        super(error.message)
      }
    }

    const tx = <A>(fn: (t: Tx) => Promise<A>): Effect.Effect<A, DagError> =>
      Effect.tryPromise({ try: () => db.sql.begin(fn) as Promise<A>, catch: (e) => e }).pipe(
        Effect.catch((e) => (e instanceof Raised ? Effect.fail(e.error) : Effect.die(e))),
      )

    const raise = (code: (typeof errorCodes)[number], message: string): never => {
      throw new Raised(fail(code, message))
    }

    const lockRun = async (t: Tx, runID: string): Promise<RunRow | undefined> =>
      ((await t`SELECT * FROM dag_run WHERE id = ${runID} FOR UPDATE`) as ReadonlyArray<RunRow>)[0]

    const loadNodes = async (t: Tx, runID: string) =>
      (await t`SELECT * FROM dag_node WHERE run_id = ${runID} ORDER BY node_id`) as ReadonlyArray<NodeRow>

    const view = (run: RunRow, nodes: ReadonlyArray<NodeRow>): RunView => ({
      id: run.id,
      machine_id: run.machine_id,
      generation: run.generation,
      revision: ms(run.revision),
      status: run.status,
      nodes: nodes.map((n) => ({ id: n.node_id, deps: n.deps, state: n.state, fence: n.fence })),
    })

    const writeNode = async (t: Tx, n: NodeRow, state: NodeState, fence = n.fence) => {
      await t`
        UPDATE dag_node SET state = ${state}, fence = ${fence}, updated_at = ${Date.now()}
        WHERE run_id = ${n.run_id} AND node_id = ${n.node_id}
      `
    }

    const settle = async (t: Tx, runID: string): Promise<RunView> => {
      const run = (await t`SELECT * FROM dag_run WHERE id = ${runID}`)[0] as RunRow
      const nodes = [...(await loadNodes(t, runID))]
      const states = new Map(nodes.map((n) => [n.node_id, n.state]))
      let moved = true
      while (moved) {
        moved = false
        for (const n of nodes) {
          if (states.get(n.node_id) !== "pending") continue
          if (!n.deps.some((d) => broken.has(states.get(d) as NodeState))) continue
          states.set(n.node_id, "skipped")
          await t`
            UPDATE dag_node SET state = 'skipped', updated_at = ${Date.now()}
            WHERE run_id = ${runID} AND node_id = ${n.node_id}
          `
          moved = true
        }
      }
      const all = [...states.values()]
      const open = all.some((s) => s === "pending" || inFlight.has(s))
      const status: RunStatus =
        run.status === "cancelling"
          ? open
            ? "cancelling"
            : "cancelled"
          : open
            ? "running"
            : all.some((s) => s === "failed" || s === "lost")
              ? "failed"
              : "succeeded"
      const finished = !open
      await t`
        UPDATE dag_run SET status = ${status}, revision = revision + 1,
          finished_at = ${finished ? Date.now() : null}
        WHERE id = ${runID}
      `
      const next = (await t`SELECT * FROM dag_run WHERE id = ${runID}`)[0] as RunRow
      return view(next, await loadNodes(t, runID))
    }

    const gate = async (t: Tx, run: RunRow): Promise<"machine_revoked" | "stale_generation" | undefined> => {
      const machine = (
        (await t`SELECT generation, revoked_at FROM machine WHERE id = ${run.machine_id}`) as ReadonlyArray<MachineGate>
      )[0]
      if (machine === undefined || machine.revoked_at !== null) return "machine_revoked"
      if (machine.generation !== run.generation) return "stale_generation"
      return undefined
    }

    const create: Interface["create"] = (input) =>
      Effect.gen(function* () {
        const problem = validate(input.nodes)
        if (problem !== undefined) return yield* Effect.fail(fail("invalid_graph", problem))
        return yield* tx(async (t) => {
          const machine = (
            (await t`
              SELECT generation FROM machine
              WHERE id = ${input.machineID} AND account_id = ${input.accountID} AND revoked_at IS NULL
              FOR SHARE
            `) as ReadonlyArray<{ generation: number }>
          )[0]
          if (machine === undefined) return raise("machine_not_found", "No such machine")
          const inserted = (await t`
            INSERT INTO dag_run (id, account_id, machine_id, generation, created_at)
            VALUES (${input.runID}, ${input.accountID}, ${input.machineID}, ${machine.generation}, ${Date.now()})
            ON CONFLICT (id) DO NOTHING
            RETURNING id
          `) as ReadonlyArray<{ id: string }>
          if (inserted[0] === undefined) {
            const run = await lockRun(t, input.runID)
            if (run === undefined || run.account_id !== input.accountID || run.machine_id !== input.machineID)
              return raise("run_conflict", "The run id is already in use")
            const nodes = await loadNodes(t, input.runID)
            if (
              !same(
                input.nodes,
                nodes.map((n) => ({ id: n.node_id, deps: n.deps })),
              )
            )
              return raise("run_conflict", "The run id is already in use with a different graph")
            return view(run, nodes)
          }
          for (const n of input.nodes)
            await t`
              INSERT INTO dag_node (run_id, node_id, deps, updated_at)
              VALUES (${input.runID}, ${n.id}, ${t.array([...n.deps], "TEXT")}, ${Date.now()})
            `
          return view((await lockRun(t, input.runID)) as RunRow, await loadNodes(t, input.runID))
        })
      })

    const owned = async (t: Tx, accountID: string, runID: string) => {
      const run = await lockRun(t, runID)
      if (run === undefined || run.account_id !== accountID) return raise("run_not_found", "No such run")
      return run as RunRow
    }

    const get: Interface["get"] = (accountID, runID) =>
      tx(async (t) => {
        const run = await owned(t, accountID, runID)
        return view(run, await loadNodes(t, runID))
      })

    const ready: Interface["ready"] = (accountID, runID) =>
      tx(async (t) => {
        const run = await owned(t, accountID, runID)
        if (run.status !== "running") return []
        const nodes = await loadNodes(t, runID)
        const ok = new Set(nodes.filter((n) => n.state === "succeeded").map((n) => n.node_id))
        return nodes.filter((n) => n.state === "pending" && n.deps.every((d) => ok.has(d))).map((n) => n.node_id)
      })

    const blocked = (reason: BlockReason): Admission => ({ outcome: "blocked", reason })

    const admit: Interface["admit"] = (input) =>
      tx(async (t): Promise<Admission> => {
        const run = await lockRun(t, input.runID)
        if (run === undefined || run.machine_id !== input.machineID) return blocked("run_not_found")
        const refused = await gate(t, run)
        if (refused !== undefined) return blocked(refused)
        const nodes = await loadNodes(t, input.runID)
        const node = nodes.find((n) => n.node_id === input.nodeID)
        if (node === undefined) return blocked("node_not_found")
        if (inFlight.has(node.state)) return { outcome: "duplicate", fence: node.fence, state: node.state }
        if (terminal.has(node.state)) return blocked("node_terminal")
        if (run.status !== "running") return blocked("run_closed")
        const ok = new Set(nodes.filter((n) => n.state === "succeeded").map((n) => n.node_id))
        if (!node.deps.every((d) => ok.has(d))) return blocked("deps_pending")
        await writeNode(t, node, "admitted", node.fence + 1)
        const next = await settle(t, input.runID)
        return { outcome: "admitted", fence: node.fence + 1, revision: next.revision }
      }).pipe(Effect.orDie)

    const report: Interface["report"] = (input) =>
      tx(async (t): Promise<ReportOutcome> => {
        const run = await lockRun(t, input.runID)
        if (run === undefined || run.machine_id !== input.machineID) return { outcome: "unknown" }
        const refused = await gate(t, run)
        if (refused !== undefined) return { outcome: "rejected", reason: refused }
        const node = (await loadNodes(t, input.runID)).find((n) => n.node_id === input.nodeID)
        if (node === undefined) return { outcome: "unknown" }
        if (node.fence !== input.fence || node.state === "pending") return { outcome: "stale_fence" }
        if (terminal.has(node.state) || node.state === input.state) return { outcome: "ignored" }
        await writeNode(t, node, input.state)
        const next = await settle(t, input.runID)
        return { outcome: "applied", revision: next.revision }
      }).pipe(Effect.orDie)

    const cancel: Interface["cancel"] = (input) =>
      tx(async (t) => {
        const run = await owned(t, input.accountID, input.runID)
        if (input.ifRevision !== undefined && input.ifRevision !== ms(run.revision))
          return raise("revision_conflict", "The run changed since it was read")
        const current = await loadNodes(t, input.runID)
        if (run.status === "running") {
          await t`
            UPDATE dag_node SET state = 'cancelled', updated_at = ${Date.now()}
            WHERE run_id = ${input.runID} AND state = 'pending'
          `
          await t`UPDATE dag_run SET status = 'cancelling', cancel_requested_at = ${Date.now()} WHERE id = ${input.runID}`
          const next = await settle(t, input.runID)
          return {
            run: next,
            interrupt: next.nodes
              .filter((n) => inFlight.has(n.state))
              .map((n) => ({ run_id: input.runID, node_id: n.id, fence: n.fence })),
          }
        }
        return {
          run: view(run, current),
          interrupt:
            run.status === "cancelling"
              ? current
                  .filter((n) => inFlight.has(n.state))
                  .map((n) => ({ run_id: input.runID, node_id: n.node_id, fence: n.fence }))
              : [],
        }
      })

    const resync: Interface["resync"] = (input) =>
      tx(async (t) => {
        const machine = (
          (await t`SELECT generation, revoked_at FROM machine WHERE id = ${input.machineID} FOR SHARE`) as ReadonlyArray<MachineGate>
        )[0]
        if (machine === undefined || machine.revoked_at !== null) return raise("machine_not_found", "No such machine")
        if (machine.generation !== input.generation)
          return raise("stale_generation", "The machine generation is out of date")

        const active = (await t`
          SELECT id FROM dag_run WHERE machine_id = ${input.machineID} AND status IN ('running', 'cancelling')
        `) as ReadonlyArray<{ id: string }>
        const runIDs = [...new Set([...active.map((r) => r.id), ...input.reports.map((r) => r.run_id)])].sort()

        let applied = 0
        const stale: Array<{ run_id: string; node_id: string }> = []
        const lost: Array<{ run_id: string; node_id: string }> = []
        const interrupt: Array<Interrupt> = []
        const touched: Array<string> = []

        for (const runID of runIDs) {
          const run = await lockRun(t, runID)
          if (run === undefined || run.machine_id !== input.machineID) {
            input.reports
              .filter((r) => r.run_id === runID)
              .forEach((r) => stale.push({ run_id: runID, node_id: r.node_id }))
            continue
          }
          const nodes = await loadNodes(t, runID)
          const mine = input.reports.filter((r) => r.run_id === runID)
          const byNode = new Map(mine.map((r) => [r.node_id, r]))
          let changed = false

          for (const r of mine) {
            const n = nodes.find((x) => x.node_id === r.node_id)
            if (n === undefined || n.fence !== r.fence || n.state === "pending")
              stale.push({ run_id: runID, node_id: r.node_id })
          }

          for (const n of nodes) {
            const r = byNode.get(n.node_id)
            const matched = r !== undefined && r.fence === n.fence && n.state !== "pending"
            if (!inFlight.has(n.state)) {
              if (matched && r.state === "running")
                interrupt.push({ run_id: runID, node_id: n.node_id, fence: n.fence })
              continue
            }
            if (!matched) {
              if (r === undefined) {
                await writeNode(t, n, "lost")
                lost.push({ run_id: runID, node_id: n.node_id })
                changed = true
              }
              continue
            }
            if (r.state !== n.state) {
              await writeNode(t, n, r.state)
              applied += 1
              changed = true
            }
            if (r.state === "running" && run.status !== "running")
              interrupt.push({ run_id: runID, node_id: n.node_id, fence: n.fence })
          }
          if (changed) touched.push(runID)
        }

        for (const runID of touched) await settle(t, runID)
        return { applied, stale, lost, interrupt } satisfies Resync
      })

    return { create, get, ready, admit, report, cancel, resync } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())
