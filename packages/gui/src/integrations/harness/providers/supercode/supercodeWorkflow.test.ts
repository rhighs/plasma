import { createServer, type IncomingMessage, type Server } from "node:http"
import type { AddressInfo } from "node:net"
import { afterEach, describe, expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"
import { confirmUltracode } from "../../../../features/sessions/model/supercodeUltracode"
import {
  controlRun,
  loadSnapshot,
  runControls,
  runSummary,
  runWaitingReason,
  stepTree,
} from "../../../../features/orchestration/model/supercodeWorkflow"

type Row = Record<string, unknown>

const run = (over: Row = {}): Row => ({
  id: "run_1",
  sessionID: "ses_1",
  workflow: "review",
  source: "dynamic",
  status: "running",
  result: null,
  time: { created: 1, updated: 1 },
  ...over,
})

const step = (over: Row = {}): Row => ({
  runID: "run_1",
  id: "s1",
  kind: "task",
  title: "Write",
  state: "completed",
  attempt: 1,
  input: null,
  result: null,
  time: { created: 1, updated: 1 },
  ...over,
})

const body = async (req: IncomingMessage): Promise<Row> => {
  const chunks: Buffer[] = []
  for await (const c of req) chunks.push(c as Buffer)
  const text = Buffer.concat(chunks).toString()
  return text ? (JSON.parse(text) as Row) : {}
}

const servers: Server[] = []

const fakeServer = async (state: { session: Row; runs: Row[]; steps: Row[] }) => {
  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://x")
    const json = (status: number, val: unknown) => {
      res.writeHead(status, { "content-type": "application/json" })
      res.end(JSON.stringify(val))
    }
    if (url.pathname === "/api/session/ses_1" && req.method === "GET") return json(200, { data: state.session })
    if (url.pathname === "/api/session/ses_1" && req.method === "PATCH") {
      const patch = await body(req)
      state.session = { ...state.session, metadata: patch.metadata }
      res.writeHead(204)
      return res.end()
    }
    if (url.pathname === "/api/session/ses_1/workflow") return json(200, { data: state.runs })
    if (url.pathname === "/api/workflow/run_1" && req.method === "GET")
      return json(200, { run: state.runs[0], steps: state.steps })
    const ctl = url.pathname.match(/^\/api\/workflow\/run_1\/(pause|resume|retry|cancel)$/)
    if (ctl) {
      const status = (state.runs[0] as { status: string }).status
      if (ctl[1] === "pause" && status !== "running")
        return json(409, { _tag: "WorkflowConflict", message: "conflict" })
      state.runs[0] = { ...state.runs[0], status: "paused" }
      return json(200, state.runs[0])
    }
    return json(404, { _tag: "NotFound" })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  servers.push(server)
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
  return {
    url,
    server,
    transport: createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "" }), headers: () => ({}) }),
  }
}

afterEach(async () => {
  await Promise.all(servers.splice(0).map((s) => new Promise((resolve) => s.close(resolve))))
})

describe("session ultracode over the generated client", () => {
  it("toggles session metadata, keeps other keys, and reflects a change from another client", async () => {
    const state = { session: { id: "ses_1", metadata: { keep: "me" } }, runs: [], steps: [] }
    const { transport, url } = await fakeServer(state)
    expect(await confirmUltracode(transport, "ses_1", true)).toBe(true)
    expect(state.session.metadata).toEqual({ keep: "me", ultracode: true })

    await fetch(`${url}/api/session/ses_1`, {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ metadata: { keep: "me", ultracode: false } }),
    })
    expect(await transport.sessionUltracode("ses_1")).toBe(false)
  })

  it("rejects a change the server does not confirm", async () => {
    const state = { session: { id: "ses_1", metadata: {} }, runs: [], steps: [] }
    const { transport } = await fakeServer(state)
    const stuck = { ...transport, setSessionUltracode: async () => undefined }
    await expect(confirmUltracode(stuck, "ses_1", true)).rejects.toThrow("did not confirm")
  })

  it("recovers the same mode after the client reconnects", async () => {
    const state = { session: { id: "ses_1", metadata: { ultracode: true } }, runs: [], steps: [] }
    const { url } = await fakeServer(state)
    const fresh = createSupercodeTransport({
      resolveEndpoint: async () => ({ url, password: "" }),
      headers: () => ({}),
    })
    expect(await fresh.sessionUltracode("ses_1")).toBe(true)
  })
})

describe("workflow controls", () => {
  it("loads runs with the selected run's steps and controls it through the server", async () => {
    const state = {
      session: { id: "ses_1" },
      runs: [run(), run({ id: "run_0", time: { created: 0, updated: 0 } })],
      steps: [step(), step({ id: "s2", parentID: "s1", state: "running", title: "Check" })],
    }
    const { transport } = await fakeServer(state)
    const snap = await loadSnapshot(transport, "ses_1")
    expect(snap.runs.map((r) => r.id)).toEqual(["run_1", "run_0"])
    expect(snap.detail?.steps).toHaveLength(2)

    const out = await controlRun(transport, snap.runs[0]!, "pause")
    expect(out).toMatchObject({ kind: "ok", run: { status: "paused" } })
    expect((await loadSnapshot(transport, "ses_1")).runs[0]?.status).toBe("paused")
  })

  it("reports a stale control rejected by the server and refuses impossible ones locally", async () => {
    const state = { session: { id: "ses_1" }, runs: [run({ status: "paused" })], steps: [] }
    const { transport } = await fakeServer(state)
    const stale = { ...(state.runs[0] as object), status: "running" } as never
    expect(await controlRun(transport, stale, "pause")).toMatchObject({ kind: "rejected" })
    expect(await controlRun(transport, run({ status: "completed" }) as never, "cancel")).toEqual({
      kind: "rejected",
      message: "Cannot cancel a completed run",
    })
  })
})

describe("workflow projection", () => {
  it("never fabricates progress and distinguishes waiting, retries and partial results", () => {
    const steps = [
      step(),
      step({ id: "a", kind: "approve", state: "waiting", title: "Ship?", parentID: "s1" }),
      step({ id: "b", state: "failed", attempt: 2, taskID: "tsk_1", error: "boom" }),
    ] as never[]
    const waiting = run({ status: "waiting" }) as never
    expect(runWaitingReason(waiting, steps)).toBe("Waiting for approval: Ship?")
    const tree = stepTree(steps)
    expect(tree.find((n) => n.step.id === "a")).toMatchObject({ depth: 1, needsApproval: true })
    expect(tree.find((n) => n.step.id === "b")).toMatchObject({ retried: true })
    expect(runSummary(run({ status: "failed" }) as never, steps)).toMatchObject({
      total: 3,
      completed: 1,
      failed: 1,
      partial: true,
    })
    expect(runSummary(run({ status: "running" }) as never, [])).toMatchObject({ total: 0, completed: 0 })
    expect(runControls("failed")).toEqual(["retry"])
    expect(runControls("paused")).toEqual(["resume", "cancel"])
  })
})
