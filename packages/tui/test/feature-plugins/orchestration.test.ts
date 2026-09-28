import { describe, expect, test } from "bun:test"
import type { TaskInfo, WorkflowStep } from "@supercode/client"
import { depth, parse, phase, visible } from "../../src/feature-plugins/orchestration"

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

describe("orchestration sidebar", () => {
  test("parses workflow controls and starts", () => {
    expect(parse("")).toBeUndefined()
    expect(parse("pause")).toEqual({ control: "pause", rest: "" })
    expect(parse("retry now")).toEqual({ control: "retry", rest: "now" })
    expect(parse("ultra fix the login bug")).toEqual({ workflow: "ultra", input: "fix the login bug" })
    expect(parse("  review  ")).toEqual({ workflow: "review", input: "" })
  })

  test("keeps active tasks and only the latest finished ones", () => {
    const tasks = [
      ...Array.from({ length: 8 }, (_, index) => task(`t${index + 1}`, "completed", { time: { created: 0, updated: 0, completed: index + 1 } })),
      task("r1", "running"),
      task("b1", "blocked"),
    ]
    const shown = visible(tasks)
    expect(shown.rows.map((item) => item.id)).toEqual(["t4", "t5", "t6", "t7", "t8", "r1", "b1"])
    expect(shown.hidden).toBe(3)
  })

  test("indents parallel workflow branches", () => {
    expect(depth(task("a", "running", { workflow: { runID: "wfr_1", stepID: "parallel#1.0/task#1" } }))).toBe(1)
    expect(depth(task("b", "running", { workflow: { runID: "wfr_1", stepID: "implement" } }))).toBe(0)
    expect(depth(task("c", "running"))).toBe(0)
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
    expect(phase([step("phase#1", "phase", "Plan"), step("plan", "task", "Plan"), step("phase#2", "phase", "Verify")])).toBe(
      "Verify",
    )
    expect(phase(undefined)).toBeUndefined()
  })
})
