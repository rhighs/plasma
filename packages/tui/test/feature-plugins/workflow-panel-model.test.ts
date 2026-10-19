import { expect, test } from "bun:test"
import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import {
  agentCounts,
  elapsed,
  freshnessLabel,
  latestWrite,
  panelCounts,
  panelRows,
  phaseWord,
  quiet,
  rowMeta,
} from "../../src/feature-plugins/orchestration/panel-model"

const NOW = 1_000_000

const run = (extra: Partial<WorkflowRun> = {}): WorkflowRun => ({
  id: "wfr_v",
  sessionID: "ses_v",
  workflow: "ultra",
  source: "builtin",
  status: "running",
  time: { created: NOW - 100_000, updated: NOW - 2_000 },
  ...extra,
})

let seq = 0
const step = (
  id: string,
  kind: WorkflowStep["kind"],
  state: WorkflowStep["state"],
  extra: Partial<WorkflowStep> = {},
): WorkflowStep => ({
  runID: "wfr_v",
  id,
  kind,
  title: id,
  state,
  attempt: 1,
  time: { created: ++seq, updated: seq * 10, started: seq * 10 },
  ...extra,
})

const task = (id: string, status: TaskInfo["status"], extra: Partial<TaskInfo> = {}): TaskInfo => ({
  id,
  title: id,
  parentID: "ses_v",
  status,
  dependencies: [],
  background: false,
  time: { created: 0, updated: 0 },
  ...extra,
})

test("rows group phases, keep runtime order and compute depth", () => {
  const rows = panelRows(
    [
      step("phase#1", "phase", "completed", { title: "Plan" }),
      step("plan", "task", "completed", { taskID: "tsk_plan" }),
      step("phase#2", "phase", "completed", { title: "Explore" }),
      step("explore.0", "task", "running", { taskID: "tsk_e0" }),
      step("wrap", "step", "running"),
      step("wrap.0", "task", "running", { parentID: "wrap" }),
      step("log#1", "log", "completed"),
    ],
    [task("tsk_plan", "completed"), task("tsk_e0", "running")],
    new Set(),
  )
  expect(rows.map((row) => [row.id, row.depth, row.group])).toEqual([
    ["phase#1", 0, true],
    ["plan", 1, false],
    ["phase#2", 0, true],
    ["explore.0", 1, false],
    ["wrap", 1, true],
    ["wrap.0", 2, false],
  ])
  expect(rows.some((row) => row.kind === "log")).toBe(false)
})

test("the newest authoritative write decides the displayed state", () => {
  const [fromTask] = panelRows(
    [step("explore.1", "task", "running", { taskID: "tsk_e1", time: { created: 1, updated: 100 } })],
    [task("tsk_e1", "waiting", { time: { created: 0, updated: 200 } })],
    new Set(),
  )
  expect(fromTask?.state).toBe("waiting")
  const [fromStep] = panelRows(
    [
      step("impl", "task", "failed", {
        taskID: "tsk_impl",
        time: { created: 1, updated: 300 },
        error: "tests failed",
      }),
    ],
    [task("tsk_impl", "completed", { time: { created: 0, updated: 200 } })],
    new Set(),
  )
  expect(fromStep?.state).toBe("failed")
  expect(fromStep?.error).toBe("tests failed")
})

test("a blocked task lists only its unfinished dependencies", () => {
  const [row] = panelRows(
    [step("guard", "task", "running", { taskID: "tsk_guard", time: { created: 1, updated: 100 } })],
    [
      task("tsk_guard", "blocked", {
        dependencies: ["tsk_ok", "tsk_open", "tsk_missing"],
        time: { created: 0, updated: 200 },
      }),
      task("tsk_ok", "completed", { title: "Already done" }),
      task("tsk_open", "running", { title: "Fetch fixture" }),
    ],
    new Set(),
  )
  expect(row?.state).toBe("blocked")
  expect(row?.blockedBy).toEqual(["Fetch fixture", "tsk_missing"])
})

test("tasks attach through their workflow step ref when the step row has no task id", () => {
  const [row] = panelRows(
    [step("impl", "task", "running")],
    [task("tsk_impl", "running", { sessionID: "ses_impl", workflow: { runID: "wfr_v", stepID: "impl" } })],
    new Set(),
  )
  expect(row?.task?.id).toBe("tsk_impl")
  expect(row?.sessionID).toBe("ses_impl")
})

test("a step with no task id never borrows a task from an earlier run of the same workflow", () => {
  const [row] = panelRows(
    [step("impl", "task", "running")],
    [
      task("tsk_previous", "completed", {
        sessionID: "ses_previous",
        workflow: { runID: "wfr_previous", stepID: "impl" },
      }),
    ],
    new Set(),
  )
  expect(row?.task).toBeUndefined()
  expect(row?.sessionID).toBeUndefined()
})

test("collapsing a group hides its rows without dropping the group", () => {
  const steps = [
    step("phase#1", "phase", "completed", { title: "Plan" }),
    step("plan", "task", "completed", { taskID: "tsk_plan" }),
    step("phase#2", "phase", "completed", { title: "Explore" }),
  ]
  const rows = panelRows(steps, [task("tsk_plan", "completed")], new Set(["phase#1"]))
  expect(rows.map((row) => row.id)).toEqual(["phase#1", "phase#2"])
})

test("elapsed covers settled and running rows and stays silent before a start", () => {
  expect(elapsed({ started: NOW - 60_000, ended: NOW - 30_000 }, NOW)).toBe(30_000)
  expect(elapsed({ started: NOW - 60_000 }, NOW)).toBe(60_000)
  expect(elapsed({}, NOW)).toBeUndefined()
})

test("quiet flags only running rows with an old write", () => {
  expect(quiet({ state: "running", updated: NOW - 300_000 }, NOW)).toBe(true)
  expect(quiet({ state: "running", updated: NOW - 1_000 }, NOW)).toBe(false)
  expect(quiet({ state: "failed", updated: NOW - 300_000 }, NOW)).toBe(false)
})

test("rowMeta names the state and its measurements", () => {
  const [row] = panelRows(
    [
      step("explore.1", "task", "running", {
        taskID: "tsk_e1",
        attempt: 2,
        time: { created: 1, updated: NOW - 300_000, started: NOW - 60_000 },
      }),
    ],
    [task("tsk_e1", "running", { owner: "explore", time: { created: 0, updated: NOW - 300_000 } })],
    new Set(),
  )
  expect(rowMeta(row!, NOW)).toBe("running · attempt 2 · explore · 1m · no update 5m")
})

test("counts separate done, running, waiting, blocked and failed units", () => {
  const rows = panelRows(
    [
      step("phase#1", "phase", "completed"),
      step("a", "task", "completed"),
      step("b", "task", "running", { taskID: "tsk_b", time: { created: 1, updated: 100 } }),
      step("c", "verify", "waiting"),
      step("d", "task", "running"),
      step("e", "task", "failed", { error: "no" }),
    ],
    [task("tsk_b", "blocked", { title: "b", time: { created: 0, updated: 200 } })],
    new Set(),
  )
  expect(panelCounts(rows)).toEqual({ total: 5, done: 1, running: 1, waiting: 1, blocked: 1, failed: 1 })
})

test("freshness reports the write age, and a broken connection as unverified", () => {
  expect(freshnessLabel("connected", NOW - 2_000, NOW)).toBe("updated 2s ago")
  expect(freshnessLabel("reconnecting", NOW - 300_000, NOW)).toBe("reconnecting · last state 5m ago")
  expect(freshnessLabel("reconnecting", undefined, NOW)).toBe("reconnecting · state unverified")
  expect(freshnessLabel("connected", undefined, NOW)).toBe("no state observed")
})

test("an unmapped runtime state degrades to unknown, not to success", () => {
  const [row] = panelRows([step("mystery", "task", "mystery" as WorkflowStep["state"])], [], new Set())
  expect(row?.state).toBe("unknown")
})

test("latestWrite takes the newest run, step or same-run task write", () => {
  const steps = [step("a", "task", "running", { time: { created: 1, updated: NOW - 5_000 } })]
  const tasks = [
    task("tsk_a", "running", { time: { created: 0, updated: NOW - 1_000 }, workflow: { runID: "wfr_v", stepID: "a" } }),
    task("tsk_other", "running", { time: { created: 0, updated: NOW }, workflow: { runID: "wfr_x", stepID: "a" } }),
  ]
  expect(latestWrite(run(), steps, tasks)).toBe(NOW - 1_000)
  expect(latestWrite(run(), [], [])).toBe(NOW - 2_000)
})

test("phase words follow the units under each phase and agent counts only count task-backed rows", () => {
  const rows = panelRows(
    [
      step("phase#1", "phase", "completed"),
      step("a", "task", "completed", { taskID: "tsk_a" }),
      step("phase#2", "phase", "running"),
      step("b", "task", "completed", { taskID: "tsk_b" }),
      step("c", "task", "running", { taskID: "tsk_c" }),
      step("phase#3", "phase", "failed"),
      step("d", "task", "failed", { taskID: "tsk_d" }),
      step("phase#4", "phase", "pending"),
      step("phase#5", "phase", "pending"),
      step("e", "task", "pending"),
      step("phase#6", "phase", "waiting"),
      step("f", "task", "waiting"),
      step("g", "verify", "completed"),
    ],
    [
      task("tsk_a", "completed", { time: { created: 0, updated: 100 } }),
      task("tsk_b", "completed", { time: { created: 0, updated: 100 } }),
      task("tsk_c", "running", { time: { created: 0, updated: 100 } }),
      task("tsk_d", "failed", { time: { created: 0, updated: 100 } }),
    ],
    new Set(),
  )
  const phases = rows.flatMap((row, idx) => (row.kind === "phase" ? [phaseWord(rows, idx)] : []))
  expect(phases).toEqual(["done", "running", "failed", "pending", "pending", "waiting"])
  expect(agentCounts(rows)).toEqual({ total: 4, done: 2, running: 1 })
})
