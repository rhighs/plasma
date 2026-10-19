import { describe, expect, test } from "bun:test"
import type { SessionMessageInfo, TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { agentTree, appendUnlistedSessions, FADE_MS, treeRows } from "../../../src/component/progress/agent-tree"
import { clock, count, formatCost } from "../../../src/component/progress/format"
import { focus, stages, status, title } from "../../../src/component/progress/pipeline"
import { activity, changes, outcome, target, verb } from "../../../src/component/progress/verb"
import { canonicalToolPart } from "../../fixture/tool-part"

const run = (status: WorkflowRun["status"], workflow = "ultra"): WorkflowRun => ({
  id: "wfr_1",
  sessionID: "ses_1",
  workflow,
  source: "builtin",
  status,
  time: { created: 0, updated: 0 },
})

let seq = 0
const step = (
  id: string,
  kind: WorkflowStep["kind"],
  title: string,
  state: WorkflowStep["state"] = "completed",
  time: Partial<WorkflowStep["time"]> = {},
): WorkflowStep => ({
  runID: "wfr_1",
  id,
  kind,
  title,
  state,
  attempt: 1,
  time: { created: ++seq, updated: seq, ...time },
})

const task = (id: string, status: TaskInfo["status"], extra: Partial<TaskInfo> = {}): TaskInfo => ({
  id,
  title: id,
  parentID: "ses_1",
  status,
  dependencies: [],
  background: false,
  time: { created: 0, updated: 0 },
  ...extra,
})

describe("format", () => {
  test("clock and count stay short", () => {
    expect(clock(4_200)).toBe("4s")
    expect(clock(60_000)).toBe("1m")
    expect(clock(72_000)).toBe("1m12")
    expect(clock(3_900_000)).toBe("1h05")
    expect(count(950)).toBe("950")
    expect(count(3_100)).toBe("3.1k")
    expect(count(8_000)).toBe("8k")
    expect(count(2_400_000)).toBe("2.4m")
  })
})

describe("pipeline stages", () => {
  const explore = [0, 1, 2, 3].map((idx) =>
    step(`explore.${idx}`, "task", `Explore ${idx}`, idx < 3 ? "completed" : "running", {
      started: 10_000,
      completed: idx < 3 ? 40_000 : undefined,
    }),
  )
  const steps = [
    step("phase#1", "phase", "Plan"),
    step("plan", "task", "Plan", "completed", { started: 0, completed: 4_000 }),
    step("log#1", "log", "Planned a medium task"),
    step("phase#2", "phase", "Explore"),
    ...explore,
  ]

  test("groups steps by phase and appends the ultra stages still to come", () => {
    const list = stages(run("running"), steps, [])
    expect(list.map((s) => s.name)).toEqual(["plan", "explore", "implement", "verify", "review", "acceptance"])
    expect(list.map((s) => s.mark)).toEqual(["done", "active", "pending", "pending", "pending", "pending"])
    expect(title(list[1]!)).toBe("explore ×4")
    expect(status(list[0]!, 70_000)).toBe("✓ 4s")
    expect(status(list[1]!, 70_000)).toBe("◐ 3/4 1m")
    expect(status(list[2]!, 70_000)).toBe("○")
    expect(focus(list)).toBe(1)
  })

  test("skips planned stages the run already passed", () => {
    const small = [
      ...steps.slice(0, 3),
      step("phase#3", "phase", "Implement"),
      step("implement", "task", "Implement", "running"),
    ]
    expect(stages(run("running"), small, []).map((s) => s.name)).toEqual([
      "plan",
      "implement",
      "verify",
      "review",
      "acceptance",
    ])
  })

  test("marks the last stage failed when the run failed and stops planning ahead", () => {
    const failed = [
      ...steps.slice(0, 3),
      step("phase#3", "phase", "Verify"),
      step("verify.0", "verify", "Verify", "failed"),
    ]
    const list = stages(run("failed"), failed, [])
    expect(list.map((s) => `${s.name}:${s.mark}`)).toEqual(["plan:done", "verify:failed"])
  })

  test("shows a paused stage without the accent state", () => {
    const list = stages(run("paused"), steps.slice(0, 5), [])
    expect(list[1]!.paused).toBe(true)
    expect(status(list[1]!, 0)).toStartWith("○ paused")
  })

  test("uses top-level steps as stages when a workflow has no phases", () => {
    const flat = [step("a", "shell", "Lint"), step("b", "task", "Fix", "running")]
    const list = stages(run("running", "custom"), flat, [
      task("t1", "running", { workflow: { runID: "wfr_1", stepID: "b" } }),
    ])
    expect(list.map((s) => `${s.name}:${s.mark}`)).toEqual(["lint:done", "fix:active"])
    expect(list[1]!.tasks.map((t) => t.id)).toEqual(["t1"])
  })

  test("a finished stage keeps the agents it ran, including those under a wrapper step", () => {
    const steps = [
      step("phase#1", "phase", "Explore"),
      step("wrap", "step", "Explore"),
      step("wrap/a", "task", "A"),
      step("wrap/b", "task", "B"),
      step("phase#2", "phase", "Implement", "running"),
      step("impl", "task", "Implement", "running"),
    ]
    const list = stages(run("running", "custom"), steps, [
      task("ta", "completed", { workflow: { runID: "wfr_1", stepID: "wrap/a" } }),
      task("tb", "completed", { workflow: { runID: "wfr_1", stepID: "wrap/b" } }),
      task("ti", "running", { workflow: { runID: "wfr_1", stepID: "impl" } }),
    ])
    expect(list.map((s) => `${s.name}:${s.mark}:${s.tasks.length}`)).toEqual(["explore:done:2", "implement:active:1"])
  })
})

describe("agent tree", () => {
  test("nests child agents, hides queued ones and drops finished rows after the fade", () => {
    const now = 100_000
    const tasks = [
      task("planner", "running", {
        agent: "planner",
        sessionID: "ses_p",
        title: "drafting plan",
        time: { created: 0, updated: 0, started: 28_000 },
      }),
      task("r1", "running", { agent: "reader", parentID: "ses_p", sessionID: "ses_r1" }),
      task("r2", "completed", {
        agent: "reader",
        parentID: "ses_p",
        time: { created: 0, updated: 0, completed: now - 5_000 },
      }),
      task("old", "completed", { time: { created: 0, updated: 0, completed: now - FADE_MS - 1 } }),
      ...["w1", "w2", "w3", "w4"].map((id) => task(id, "pending")),
    ]
    const tree = agentTree(tasks, now, (t) => (t.id === "r1" ? { activity: "reading src/db.ts", tokens: 2_100 } : {}))
    expect(tree.rows.map((r) => `${r.prefix}${r.name}:${r.activity}:${r.mark}`)).toEqual([
      "planner:drafting plan:active",
      "├── reader:reading src/db.ts:active",
      "└── reader:r2:done",
    ])
    expect(tree.rows[0]!.elapsed).toBe(72_000)
    expect(tree.rows[1]!.tokens).toBe(2_100)
  })

  test("leaves no roster behind once nothing runs", () => {
    // Queued work never holds the roster open; a waiting task is running, held on a person.
    expect(agentTree([task("a", "pending"), task("b", "blocked"), task("c", "ready")], 0).rows).toEqual([])
    expect(
      agentTree([task("done", "completed", { time: { created: 0, updated: 0, completed: 0 } })], FADE_MS).rows,
    ).toEqual([])
    expect(agentTree([task("w", "waiting")], 0).rows.map((r) => r.mark)).toEqual(["active"])
  })

  test("keeps running children visible when their task row has not arrived yet", () => {
    const rows = appendUnlistedSessions(
      [{ id: "t1", sessionID: "ses_a", name: "build", activity: "refactor jwt", mark: "active", prefix: "" }],
      [
        { id: "ses_a", agent: "build", title: "refactor jwt" },
        { id: "ses_b", agent: "explore", title: "find flaky test" },
        { id: "ses_c", title: "no agent yet" },
      ],
    )
    expect(rows.map((row) => `${row.name}:${row.activity}:${row.mark}`)).toEqual([
      "build:refactor jwt:active",
      "explore:find flaky test:active",
      "no agent yet::active",
    ])
  })

  test("resolves the cursor and the session on screen", () => {
    const tree = agentTree(
      [
        task("planner", "running", { agent: "planner", sessionID: "ses_p" }),
        task("reader", "running", { agent: "reader", parentID: "ses_p", sessionID: "ses_r" }),
      ],
      0,
    )
    const rows = treeRows(tree, { sessionID: "ses_p", selected: 1 })
    expect(rows.map((r) => `${r.name}:${r.cursor ? "cursor" : "-"}:${r.here ? "here" : "-"}`)).toEqual([
      "planner:-:here",
      "reader:cursor:-",
    ])
    // Inside a child, the row for the session on screen walks back to the session that started it.
    expect(treeRows(tree, { sessionID: "ses_r" }).find((r) => r.here)?.parentID).toBe("ses_p")
  })
})

describe("tool phrases", () => {
  const fmt = (p: string) => p
  test("describes tools with a verb, a target and an outcome", () => {
    const shell = canonicalToolPart("bash", {
      status: "completed",
      input: { command: "bun test\n--watch" },
      content: [{ type: "text", text: "" }],
      metadata: { exit: 0 },
    })
    expect(`${verb(shell.name).past}${target(shell, fmt)} · ${outcome(shell)}`).toBe("bun test · exit 0")
    const grep = canonicalToolPart("grep", {
      status: "completed",
      input: { pattern: "retry" },
      content: [{ type: "text", text: "" }],
      metadata: { matches: 14 },
    })
    expect(`${verb(grep.name).past} ${target(grep, fmt)} · ${outcome(grep)}`).toBe('Searched "retry" · 14 hits')
    const edit = canonicalToolPart("edit", {
      status: "completed",
      input: { path: "src/x.ts" },
      content: [{ type: "text", text: "" }],
      metadata: { files: [{ file: "src/x.ts", additions: 6, deletions: 1 }] },
    })
    expect(changes(edit)).toEqual({ add: 6, del: 1 })
    expect(verb("edit").ing).toBe("editing")
  })

  test("reads the live activity of an unfinished turn", () => {
    const edit = canonicalToolPart("edit", { status: "running", input: { path: "src/auth.ts" }, metadata: {} })
    const msg = {
      type: "assistant",
      id: "m1",
      agent: "build",
      model: { id: "m", providerID: "p" },
      time: { created: 0 },
      content: [edit],
    } as unknown as SessionMessageInfo
    expect(activity([msg], fmt)).toBe("editing src/auth.ts")
    expect(activity([{ ...msg, time: { created: 0, completed: 1 } } as SessionMessageInfo], fmt)).toBeUndefined()
  })
})

describe("formatCost", () => {
  test("prints only spend that happened", () => {
    expect(formatCost(undefined)).toBe("")
    expect(formatCost(0)).toBe("")
    expect(formatCost(Number.NaN)).toBe("")
    expect(formatCost(-1)).toBe("")
    expect(formatCost(0.0001)).toBe("<$0.01")
    expect(formatCost(0.0049)).toBe("<$0.01")
    expect(formatCost(0.01)).toBe("$0.01")
    expect(formatCost(1.234)).toBe("$1.23")
  })
})
