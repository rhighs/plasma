import { describe, expect, test } from "bun:test"
import type { TaskInfo, WorkflowRun, WorkflowStep } from "@supercode/client"
import { currentRun, orchestration, setRuns, setTasks, upsertTask } from "../../src/context/orchestration"
import { depth, parse, phase, roomToOpen, visible } from "../../src/feature-plugins/orchestration"

const task = (id: string, status: TaskInfo["status"], extra: Partial<TaskInfo> = {}): TaskInfo => ({
  id,
  title: id,
  parentID: "ses_parent",
  status,
  dependencies: [],
  background: false,
  time: { created: 0, updated: Number(id.replace(/\D/g, "")) || 0 },
  ...extra,
})

describe("room navigation", () => {
  const event = { channel: { id: "chn_1", rootID: "ses_root", rule: "room" } }

  test("opens a room created for the tree the user is viewing", () => {
    expect(roomToOpen(event, { type: "session", sessionID: "ses_child" }, () => "ses_root")).toEqual({
      sessionID: "ses_root",
      channelID: "chn_1",
    })
  })

  test("ignores ordinary channels, other trees and non-session routes", () => {
    expect(
      roomToOpen(
        { channel: { id: "chn_1", rootID: "ses_root", rule: "static" } },
        { type: "session", sessionID: "ses_a" },
        () => "ses_root",
      ),
    ).toBeUndefined()
    expect(
      roomToOpen(
        { channel: { id: "chn_1", rootID: "ses_other", rule: "room" } },
        { type: "session", sessionID: "ses_a" },
        () => "ses_root",
      ),
    ).toBeUndefined()
    expect(roomToOpen(event, { type: "home" }, () => "ses_root")).toBeUndefined()
  })
})

describe("orchestration sidebar", () => {
  test("parses workflow controls and starts", () => {
    expect(parse("")).toBeUndefined()
    expect(parse("pause")).toEqual({ control: "pause", rest: "" })
    expect(parse("retry now")).toEqual({ control: "retry", rest: "now" })
    expect(parse("ultra fix the login bug")).toEqual({ workflow: "ultra", input: "fix the login bug" })
    expect(parse("  review  ")).toEqual({ workflow: "review", input: "" })
    expect(parse("run status check it")).toEqual({ workflow: "status", input: "check it" })
    expect(parse("run")).toEqual({ workflow: "run", input: "" })
  })

  test("shows the active run, else the newest one", () => {
    const run = (id: string, status: WorkflowRun["status"]): WorkflowRun => ({
      id,
      sessionID: "ses_runs",
      workflow: "ultra",
      source: "builtin",
      status,
      time: { created: 0, updated: 0 },
    })
    setRuns("ses_runs", [run("wfr_3", "completed"), run("wfr_2", "completed"), run("wfr_1", "failed")])
    expect(currentRun("ses_runs")?.id).toBe("wfr_3")
    setRuns("ses_runs", [run("wfr_3", "completed"), run("wfr_2", "paused"), run("wfr_1", "failed")])
    expect(currentRun("ses_runs")?.id).toBe("wfr_2")
  })

  test("files nested tasks under the root session and indents them", () => {
    const child = task("c1", "running", { parentID: "ses_root", sessionID: "ses_child" })
    setTasks("ses_root", [child])
    const grand = task("g1", "running", { parentID: "ses_child", sessionID: "ses_grand" })
    upsertTask(grand)
    upsertTask(task("g2", "running", { parentID: "ses_grand" }))
    const list = orchestration.tasks["ses_root"] ?? []
    expect(list.map((item) => item.id)).toEqual(["c1", "g1", "g2"])
    expect(orchestration.tasks["ses_child"] ?? []).toEqual([])
    expect(list.map((item) => depth(item, list))).toEqual([0, 1, 2])
  })

  test("keeps active tasks and only the latest finished ones", () => {
    const tasks = [
      ...Array.from({ length: 8 }, (_, index) =>
        task(`t${index + 1}`, "completed", { time: { created: 0, updated: 0, completed: index + 1 } }),
      ),
      task("r1", "running"),
      task("b1", "blocked"),
    ]
    const shown = visible(tasks)
    expect(shown.rows.map((item) => item.id)).toEqual(["t4", "t5", "t6", "t7", "t8", "r1", "b1"])
    expect(shown.hidden).toBe(3)
  })

  test("indents parallel workflow branches", () => {
    expect(depth(task("a", "running", { workflow: { runID: "wfr_1", stepID: "parallel#1.0/task#1" } }), [])).toBe(1)
    expect(depth(task("b", "running", { workflow: { runID: "wfr_1", stepID: "implement" } }), [])).toBe(0)
    expect(depth(task("c", "running"), [])).toBe(0)
  })

  test("shows the latest phase", () => {
    const step = (id: string, kind: WorkflowStep["kind"], title: string): WorkflowStep => ({
      runID: "wfr_1",
      id,
      kind,
      title,
      state: "completed",
      attempt: 1,
      time: { created: 0, updated: 0 },
    })
    expect(
      phase([step("phase#1", "phase", "Plan"), step("plan", "task", "Plan"), step("phase#2", "phase", "Verify")]),
    ).toBe("Verify")
    expect(phase(undefined)).toBeUndefined()
  })
})
