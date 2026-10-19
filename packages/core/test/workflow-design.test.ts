import { describe, expect, test } from "bun:test"
import { existsSync } from "fs"
import path from "path"
import { Effect, Schedule } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { Database } from "@supercode/core/database/database"
import { Bus } from "@supercode/core/bus"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Job } from "@supercode/core/job"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Mailbox } from "@supercode/core/mailbox"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { Task } from "@supercode/core/task"
import { Workflow } from "@supercode/core/workflow"
import type { Context } from "@supercode/core/workflow/api"
import { WorkflowDesign } from "@supercode/core/workflow/design"
import type { Workflow as WorkflowSchema } from "@supercode/schema/workflow"
import { tmpdirScoped } from "./fixture/tmpdir"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Job.node,
      Session.node,
      SessionExecution.node,
      LocationServiceMap.node,
      Task.node,
      Mailbox.node,
      Workflow.node,
    ]),
    [SessionExecution.node.replace(SessionExecution.noopLayer), Global.node.replace(tempGlobalLayer), offlineModels],
  ),
)

const design = (over: Partial<WorkflowSchema.Design> = {}): WorkflowSchema.Design => ({
  name: "ship",
  revision: 0,
  roles: [
    { id: "dev", name: "Developer", agent: "general" },
    { id: "rev", name: "Reviewer" },
  ],
  tasks: [
    { id: "build", title: "Build", prompt: "Build it", role: "dev", dependsOn: [] },
    {
      id: "review-a",
      title: "Review A",
      prompt: "Review",
      role: "rev",
      dependsOn: ["build"],
      gate: { kind: "review", repair: { task: "build", max: 2 } },
    },
    {
      id: "review-b",
      title: "Review B",
      prompt: "Review",
      role: "rev",
      dependsOn: ["build"],
      gate: { kind: "review" },
    },
    {
      id: "tests",
      title: "Tests",
      prompt: "Run tests",
      role: "dev",
      dependsOn: ["review-a", "review-b"],
      gate: { kind: "test", commands: ["true"] },
    },
  ],
  ...over,
})

describe("WorkflowDesign.validate", () => {
  test("accepts a multi-branch design with reviewers, a test gate and a bounded repair loop", () => {
    expect(WorkflowDesign.validate(design())).toEqual([])
    expect(WorkflowDesign.levels(design()).map((l) => l.map((t) => t.id))).toEqual([
      ["build"],
      ["review-a", "review-b"],
      ["tests"],
    ])
  })

  test("rejects unknown references, loops and unbounded repairs with actionable reasons", () => {
    const base = design()
    const tasks = (fn: (t: WorkflowSchema.DesignTask) => WorkflowSchema.DesignTask) => base.tasks.map(fn)
    expect(
      WorkflowDesign.validate(design({ tasks: tasks((t) => (t.id === "build" ? { ...t, role: "ghost" } : t)) })),
    ).toEqual(['Task "build" uses unknown role "ghost"; add the role or pick an existing one'])
    expect(
      WorkflowDesign.validate(design({ tasks: tasks((t) => (t.id === "tests" ? { ...t, dependsOn: ["nope"] } : t)) })),
    ).toContain('Task "tests" depends on unknown task "nope"')
    expect(
      WorkflowDesign.validate(
        design({ tasks: tasks((t) => (t.id === "build" ? { ...t, dependsOn: ["tests"] } : t)) }),
      )[0],
    ).toContain("Dependencies form a loop")
    expect(
      WorkflowDesign.validate(
        design({
          tasks: tasks((t) =>
            t.id === "review-a" ? { ...t, gate: { kind: "review", repair: { task: "build", max: 99 } } } : t,
          ),
        }),
      ),
    ).toEqual(['Repair loop on "review-a" must run between 1 and 5 times, not 99'])
    expect(
      WorkflowDesign.validate(
        design({
          tasks: tasks((t) =>
            t.id === "review-a" ? { ...t, gate: { kind: "review", repair: { task: "tests", max: 1 } } } : t,
          ),
        }),
      ),
    ).toEqual(['Repair target "tests" must be a task that "review-a" depends on'])
    expect(WorkflowDesign.validate(design({ tasks: [] }))).toEqual(["Add at least one task"])
  })
})

describe("WorkflowDesign.parseRevision", () => {
  test("keeps the base revision and source, and refuses invalid or unparseable replies", () => {
    const reply = "Here you go:\n```json\n" + JSON.stringify(design({ revision: 99 })) + "\n```"
    expect(WorkflowDesign.parseRevision(reply, { revision: 3, source: "project" })).toMatchObject({
      ok: true,
      design: { name: "ship", revision: 3, source: "project" },
    })
    expect(WorkflowDesign.parseRevision("no json at all", { revision: 0 })).toMatchObject({ ok: false })
    const loop = JSON.stringify(
      design({ tasks: design().tasks.map((t) => (t.id === "build" ? { ...t, dependsOn: ["tests"] } : t)) }),
    )
    const res = WorkflowDesign.parseRevision(loop, { revision: 0 })
    expect(res.ok ? "" : res.message).toContain("Dependencies form a loop")
  })

  test("builds a prompt that carries the current design and the requested change", () => {
    const prompt = WorkflowDesign.revisePrompt(design(), "add a security reviewer")
    expect(prompt).toContain('"review-a"')
    expect(prompt).toContain("add a security reviewer")
  })
})

type Call = { kind: string; id: string; prompt?: string }

const fakeCtx = (verdicts: boolean[]) => {
  const calls: Call[] = []
  const ctx = {
    input: "ship the feature",
    verifyCommands: [],
    phase: () => undefined,
    fail: (reason: string) => {
      throw new Error(reason)
    },
    parallel: (branches: ReadonlyArray<() => Promise<unknown>>) => Promise.all(branches.map((b) => b())),
    task: async (opts: { id?: string; prompt: string; json?: boolean }) => {
      calls.push({ kind: opts.json ? "review" : "task", id: opts.id ?? "", prompt: opts.prompt })
      if (!opts.json) return { id: opts.id, sessionID: "s", status: "completed", text: `done ${opts.id}` }
      const approved = opts.id === "review-a" || opts.id?.startsWith("review-a:") ? (verdicts.shift() ?? true) : true
      return {
        id: opts.id,
        sessionID: "s",
        status: "completed",
        text: "",
        data: { approved, findings: approved ? [] : ["missing null check"] },
      }
    },
    verify: async (opts: { id?: string }) => {
      calls.push({ kind: "verify", id: opts.id ?? "" })
      return { ok: true, checks: [] }
    },
    approve: async () => true,
  }
  return { ctx: ctx as unknown as Context, calls }
}

describe("WorkflowDesign.run", () => {
  test("runs dependencies first, repairs a failed review once, then passes the test gate", async () => {
    const { ctx, calls } = fakeCtx([false, true])
    const out = await WorkflowDesign.run(ctx, design())
    expect(calls.map((c) => c.id)).toEqual([
      "build",
      "review-a",
      "review-b",
      "build:repair1",
      "review-a:retry1",
      "tests",
    ])
    expect(calls.find((c) => c.id === "build:repair1")?.prompt).toContain("missing null check")
    expect(calls.find((c) => c.id === "review-a")?.prompt).toContain("done build")
    expect(out.tests).toBe("tests passed")
  })

  test("fails the run once the repair budget is spent", async () => {
    const { ctx, calls } = fakeCtx([false, false, false])
    await expect(WorkflowDesign.run(ctx, design())).rejects.toThrow("Review A did not pass after 2 repair attempts")
    expect(calls.filter((c) => c.id.startsWith("build:repair"))).toHaveLength(2)
    expect(calls.some((c) => c.id === "tests")).toBe(false)
  })
})

const settle = (workflows: Workflow.Interface, id: Workflow.RunID) =>
  workflows.get(id).pipe(
    Effect.map((detail) => detail.run),
    Effect.repeat({
      until: (run) => run.status === "failed" || run.status === "completed",
      schedule: Schedule.spaced("20 millis"),
    }),
    Effect.timeout("20 seconds"),
  )

describe("Workflow design service", () => {
  it.live("saves revisions with a stale-revision conflict, lists the design and runs it by name", () =>
    Effect.gen(function* () {
      const dir = yield* tmpdirScoped()
      const sessions = yield* Session.Service
      const workflows = yield* Workflow.Service
      const session = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
      })
      const gate = (cmd: string): WorkflowSchema.Design => ({
        name: "gate",
        revision: 0,
        roles: [{ id: "dev", name: "Developer" }],
        tasks: [
          {
            id: "check",
            title: "Check",
            prompt: "check",
            role: "dev",
            dependsOn: [],
            gate: { kind: "test", commands: [cmd] },
          },
        ],
      })

      const bad = yield* workflows
        .saveDesign({ sessionID: session.id, design: design({ tasks: [] }), scope: "project" })
        .pipe(Effect.flip)
      expect(bad._tag).toBe("Workflow.StartError")

      const first = yield* workflows.saveDesign({ sessionID: session.id, design: gate("true"), scope: "project" })
      expect(first).toMatchObject({ revision: 1, source: "project" })
      expect(existsSync(path.join(dir.path, ".supercode", "workflows", "gate.design.json"))).toBe(true)

      const second = yield* workflows.saveDesign({
        sessionID: session.id,
        design: first,
        scope: "project",
        expectedRevision: 1,
      })
      expect(second.revision).toBe(2)
      const stale = yield* workflows
        .saveDesign({ sessionID: session.id, design: first, scope: "project", expectedRevision: 1 })
        .pipe(Effect.flip)
      expect(stale._tag).toBe("Workflow.StateError")

      expect((yield* workflows.designs(session.id)).map((d) => [d.name, d.revision])).toEqual([["gate", 2]])
      const defs = yield* workflows.definitions(session.id)
      expect(defs.find((d) => d.name === "gate")).toMatchObject({ source: "project", phases: [{ title: "Stage 1" }] })

      const run = yield* workflows.start({ sessionID: session.id, workflow: "gate" })
      const done = yield* settle(workflows, run.id)
      expect(done.status).toBe("completed")
      const detail = yield* workflows.get(run.id)
      expect(detail.steps.some((s) => s.id.includes("check") && s.kind === "verify" && s.state === "completed")).toBe(
        true,
      )

      yield* workflows.saveDesign({
        sessionID: session.id,
        design: gate("false"),
        scope: "project",
        expectedRevision: 2,
      })
      const failing = yield* workflows.start({ sessionID: session.id, workflow: "gate" })
      const failed = yield* settle(workflows, failing.id)
      expect(failed.status).toBe("failed")
      expect(failed.error).toContain("Check did not pass")
    }),
  )
})
