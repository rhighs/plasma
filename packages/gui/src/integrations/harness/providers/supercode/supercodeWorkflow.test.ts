import { createServer, type IncomingMessage, type Server } from "node:http"
import type { AddressInfo } from "node:net"
import { afterEach, describe, expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"
import { confirmUltracode } from "../../../../features/sessions/model/supercodeUltracode"
import {
  addTask,
  designDirty,
  designGraph,
  nodeWhy,
  patchTask,
  removeTask,
  reviseDesign,
  saveDesign,
  setTaskGate,
} from "../../../../features/orchestration/model/supercodeDesign"
import {
  approvalForms,
  approvalMessage,
  controlRun,
  decideApproval,
  launchWorkflow,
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

type FakeState = {
  session: Row
  runs: Row[]
  steps: Row[]
  definitions?: Row[]
  forms?: Row[]
  designs?: Row[]
  answers?: Row[]
  started?: Row[]
}

const design = (over: Row = {}): Row => ({
  name: "ship",
  revision: 1,
  roles: [{ id: "dev", name: "Developer" }],
  tasks: [{ id: "build", title: "Build", prompt: "p", role: "dev", dependsOn: [] }],
  ...over,
})

const fakeServer = async (state: FakeState) => {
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
    if (url.pathname === "/api/session/ses_1/workflow" && req.method === "POST") {
      const payload = await body(req)
      if (!(state.definitions ?? []).some((d) => d.name === payload.workflow))
        return json(400, { _tag: "InvalidRequestError", message: `Unknown workflow: ${String(payload.workflow)}` })
      state.started = [...(state.started ?? []), payload]
      const started = run({ id: "run_new", workflow: payload.workflow, input: payload.input, status: "running" })
      state.runs = [started, ...state.runs]
      return json(200, started)
    }
    if (url.pathname === "/api/session/ses_1/workflow") return json(200, { data: state.runs })
    if (url.pathname === "/api/session/ses_1/workflow/definition") return json(200, { data: state.definitions ?? [] })
    if (url.pathname === "/api/session/ses_1/form") return json(200, { data: state.forms ?? [] })
    const reply = url.pathname.match(/^\/api\/session\/ses_1\/form\/([^/]+)\/reply$/)
    if (reply) {
      if (!(state.forms ?? []).some((f) => f.id === reply[1]))
        return json(404, { _tag: "FormNotFoundError", message: "Form not found" })
      state.answers = [...(state.answers ?? []), (await body(req)).answer as Row]
      state.forms = (state.forms ?? []).filter((f) => f.id !== reply[1])
      res.writeHead(204)
      return res.end()
    }
    if (url.pathname === "/api/session/ses_1/workflow/design" && req.method === "GET")
      return json(200, { data: state.designs ?? [] })
    if (url.pathname === "/api/session/ses_1/workflow/design" && req.method === "PUT") {
      const payload = await body(req)
      const cur = (state.designs ?? []).find((d) => d.name === (payload.design as Row).name)
      if (payload.expectedRevision !== undefined && (cur?.revision ?? 0) !== payload.expectedRevision)
        return json(409, { _tag: "ConflictError", message: "Workflow ship is at revision 2, not 1" })
      const saved = { ...(payload.design as Row), revision: ((cur?.revision as number | undefined) ?? 0) + 1 }
      state.designs = [...(state.designs ?? []).filter((d) => d !== cur), saved]
      return json(200, saved)
    }
    if (url.pathname === "/api/session/ses_1/workflow/design/revise") {
      const payload = await body(req)
      if (payload.instruction === "loop")
        return json(400, { _tag: "InvalidRequestError", message: "Dependencies form a loop (a -> b -> a)" })
      const cur = payload.design as Row | undefined
      const extra = { id: "extra", title: "Extra", prompt: "p", role: "dev", dependsOn: [] }
      return json(200, design({ revision: cur?.revision ?? 0, tasks: [...((cur?.tasks as Row[]) ?? []), extra] }))
    }
    if (url.pathname === "/api/workflow/run_1" && req.method === "GET")
      return json(200, { run: state.runs[0], steps: state.steps })
    if (url.pathname === "/api/workflow/run_new" && req.method === "GET")
      return json(200, { run: state.runs[0], steps: [] })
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

describe("saved workflow launch", () => {
  it("lists saved workflows with the snapshot and starts one by name with its input", async () => {
    const state: FakeState = {
      session: { id: "ses_1" },
      runs: [],
      steps: [],
      definitions: [{ name: "review", source: "project" }],
    }
    const { transport } = await fakeServer(state)
    expect((await loadSnapshot(transport, "ses_1")).definitions.map((d) => d.name)).toEqual(["review"])

    const out = await launchWorkflow(transport, "ses_1", "review", "  check the diff  ")
    expect(out).toMatchObject({ kind: "ok", run: { id: "run_new", workflow: "review" } })
    expect(state.started).toEqual([{ workflow: "review", input: "check the diff" }])
    expect((await loadSnapshot(transport, "ses_1")).runs.map((r) => r.id)).toEqual(["run_new"])
  })

  it("rejects an unknown or empty workflow without starting anything", async () => {
    const state: FakeState = { session: { id: "ses_1" }, runs: [], steps: [], definitions: [] }
    const { transport } = await fakeServer(state)
    expect(await launchWorkflow(transport, "ses_1", "ghost", "")).toEqual({
      kind: "rejected",
      message: expect.stringContaining("Unknown workflow: ghost"),
    })
    expect(await launchWorkflow(transport, "ses_1", "", "")).toMatchObject({ kind: "rejected" })
    expect(state.started).toBeUndefined()
  })
})

describe("workflow approval", () => {
  const form = (id: string, runID: string): Row => ({
    id,
    title: "Ship?",
    metadata: { kind: "workflow.approve", runID },
    fields: [{ key: "decision", type: "string", description: "Deploy to staging", required: true }],
  })

  it("surfaces only the selected run's approval forms and answers with the decision", async () => {
    const state: FakeState = {
      session: { id: "ses_1" },
      runs: [run({ status: "waiting" })],
      steps: [],
      forms: [
        form("frm_1", "run_1"),
        form("frm_2", "run_2"),
        { id: "frm_q", title: "Q", metadata: { kind: "question" }, fields: [] },
      ],
    }
    const { transport } = await fakeServer(state)
    const snap = await loadSnapshot(transport, "ses_1")
    const mine = approvalForms(snap.forms, "run_1")
    expect(mine.map((f) => f.id)).toEqual(["frm_1"])
    expect(approvalMessage(mine[0]!)).toBe("Deploy to staging")

    expect(await decideApproval(transport, "ses_1", mine[0]!, "approve")).toEqual({ kind: "ok" })
    expect(state.answers).toEqual([{ decision: "approve" }])
    expect(approvalForms((await loadSnapshot(transport, "ses_1")).forms, "run_1")).toEqual([])
  })

  it("reports an approval that was already answered elsewhere", async () => {
    const state: FakeState = { session: { id: "ses_1" }, runs: [run()], steps: [], forms: [] }
    const { transport } = await fakeServer(state)
    const gone = form("frm_1", "run_1") as never
    expect(await decideApproval(transport, "ses_1", gone, "reject")).toMatchObject({ kind: "rejected" })
    expect(state.answers).toBeUndefined()
  })
})

describe("workflow designer contract", () => {
  it("proposes without saving, saves the next revision and surfaces conflicts and rejections", async () => {
    const state: FakeState = { session: { id: "ses_1" }, runs: [], steps: [], designs: [design()] }
    const { transport } = await fakeServer(state)
    const current = (await transport.workflowDesigns("ses_1"))[0]!

    const proposed = await reviseDesign(transport, { sessionID: "ses_1", instruction: "add extra", design: current })
    expect(proposed).toMatchObject({ kind: "ok", design: { tasks: [{ id: "build" }, { id: "extra" }] } })
    expect((state.designs?.[0] as { tasks: unknown[] }).tasks).toHaveLength(1)

    expect(await reviseDesign(transport, { sessionID: "ses_1", instruction: "loop" })).toEqual({
      kind: "rejected",
      message: "Dependencies form a loop (a -> b -> a)",
    })
    expect(await reviseDesign(transport, { sessionID: "ses_1", instruction: "  " })).toMatchObject({
      kind: "rejected",
    })

    const saved = await saveDesign(transport, { sessionID: "ses_1", design: (proposed as { design: never }).design })
    expect(saved).toMatchObject({ kind: "ok", design: { revision: 2 } })
    const stale = await saveDesign(transport, { sessionID: "ses_1", design: current })
    expect(stale).toEqual({ kind: "conflict", message: "Workflow ship is at revision 2, not 1" })
  })

  it("projects runtime steps onto the saved graph with attempts, waiting reasons and stale state", () => {
    const d = design({
      roles: [
        { id: "dev", name: "Developer" },
        { id: "rev", name: "Reviewer" },
      ],
      tasks: [
        { id: "build", title: "Build", prompt: "p", role: "dev", dependsOn: [] },
        {
          id: "review",
          title: "Review",
          prompt: "p",
          role: "rev",
          dependsOn: ["build"],
          gate: { kind: "review", repair: { task: "build", max: 2 } },
        },
        { id: "ok", title: "Approve", prompt: "p", role: "dev", dependsOn: ["review"], gate: { kind: "approval" } },
      ],
    }) as never
    const steps = [
      step({ id: "build", state: "completed", time: { created: 1, updated: 1 } }),
      step({ id: "review", state: "failed", error: "missing check", time: { created: 2, updated: 2 } }),
      step({ id: "build:repair1", state: "running", time: { created: 3, updated: 3 } }),
    ] as never[]
    const g = designGraph(d, steps)
    expect(g.levels.map((l) => l.map((n) => n.task.id))).toEqual([["build"], ["review"], ["ok"]])
    expect(g.edges).toEqual([
      { from: "build", to: "review" },
      { from: "review", to: "ok" },
    ])
    const by = Object.fromEntries(g.nodes.map((n) => [n.task.id, n]))
    expect(by.build).toMatchObject({ state: "running" })
    expect(by.build!.attempts.map((s) => s.id)).toEqual(["build", "build:repair1"])
    expect(by.review).toMatchObject({ state: "failed" })
    expect(nodeWhy(by.review!)).toBe("missing check")
    expect(by.ok).toMatchObject({ state: "planned", blockedBy: ["review"] })
    expect(nodeWhy(by.ok!)).toBe("Waiting for review")
    expect(designGraph(d, steps, true).nodes.find((n) => n.task.id === "build")?.state).toBe("interrupted")
    expect(designGraph(d).nodes.every((n) => n.state === "planned")).toBe(true)
  })

  it("edits tasks without leaving dangling references", () => {
    const base = design({
      tasks: [
        { id: "a", title: "A", prompt: "", role: "dev", dependsOn: [] },
        {
          id: "b",
          title: "B",
          prompt: "",
          role: "dev",
          dependsOn: ["a"],
          gate: { kind: "review", repair: { task: "a", max: 1 } },
        },
      ],
    }) as never
    const removed = removeTask(base, "a")
    expect(removed.tasks).toEqual([
      { id: "b", title: "B", prompt: "", role: "dev", dependsOn: [], gate: { kind: "review" } },
    ])
    expect(addTask(removed).tasks.map((t) => t.id)).toEqual(["b", "task1"])
    expect(setTaskGate(base, "b", "").tasks[1]).not.toHaveProperty("gate")
    expect(designDirty(base, patchTask(base, "a", { title: "A2" }))).toBe(true)
    expect(designDirty(base, base)).toBe(false)
  })
})
