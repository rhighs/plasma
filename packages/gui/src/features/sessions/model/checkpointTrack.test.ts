// @vitest-environment happy-dom
import { beforeEach, expect, it, vi } from "vitest"
import { invoke } from "@tauri-apps/api/core"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))

let edits: typeof import("./checkpointEdits")
let checkpoint: typeof import("./checkpoint")
beforeEach(async () => {
  vi.resetModules()
  vi.mocked(invoke).mockReset().mockResolvedValue(undefined)
  checkpoint = await import("./checkpoint")
  edits = await import("./checkpointEdits")
})

const edit = (status?: string) =>
  ({
    type: status ? "tool.updated" : "tool.started",
    callId: "e1",
    kind: "edit",
    title: "Edit a.ts",
    paths: ["a.ts"],
    preview: { kind: "write", path: "a.ts" },
    ...(status ? { status } : {}),
  }) as never

it("records a worker's baseline, pre-edit snapshot and post-edit capture so the delta survives the worker ending", async () => {
  const changed = vi.fn()
  const off = checkpoint.subscribeReviewChanged(changed)
  const turn = await checkpoint.beginSessionTurn("worker", "/wt", [])
  edits.trackSessionEdits("worker", "/wt", edit())
  edits.trackSessionEdits("worker", "/wt", edit("completed"))
  await checkpoint.finishSessionTurn("worker", "/wt", { turnId: turn })
  expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).toEqual([
    "session_checkpoint_begin_turn",
    "session_checkpoint_prepare",
    "session_checkpoint_capture",
    "session_checkpoint_finish_turn",
  ])
  expect(invoke).toHaveBeenCalledWith("session_checkpoint_capture", {
    sessionId: "worker",
    cwd: "/wt",
    paths: ["a.ts"],
  })
  expect(changed).toHaveBeenCalledWith("worker")
  off()
})

it("ignores reads and the home placeholder", async () => {
  edits.trackSessionEdits("worker", "~", edit())
  edits.trackSessionEdits("worker", "/wt", {
    type: "tool.started",
    callId: "r",
    kind: "read",
    title: "Read a.ts",
    paths: ["a.ts"],
  } as never)
  await checkpoint.flushSessionCheckpoint("worker")
  expect(invoke).not.toHaveBeenCalled()
})
