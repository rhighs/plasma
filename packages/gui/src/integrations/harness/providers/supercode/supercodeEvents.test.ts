import { describe, expect, it } from "vitest"
import type { Session } from "../../../../features/sessions/model/session"
import { applyHarnessEvent } from "../../core/apply"
import { toHarnessEvent } from "./supercodeTransport"

const ev = (type: string, data: unknown) => ({ type, data })

describe("toHarnessEvent", () => {
  it("maps a tool call lifecycle that folds into one transcript row", () => {
    const events = [
      ev("session.tool.input.started", { id: "c1", name: "read" }),
      ev("session.tool.called", { id: "c1", input: {} }),
      ev("session.tool.success", { id: "c1", content: [] }),
    ].map(toHarnessEvent)
    expect(events.map((e) => e?.type)).toEqual(["tool.started", "tool.updated", "tool.updated"])
    const session = events.reduce((s, e) => (e ? applyHarnessEvent(s, e) : s), { blocks: [] } as unknown as Session)
    const tools = session.blocks.filter((b) => b.tool?.callId === "c1")
    expect(tools).toHaveLength(1)
    expect(tools[0].tool).toMatchObject({ status: "completed" })
    expect(tools[0].streaming).toBe(false)
  })

  it("carries a tool failure message", () => {
    expect(toHarnessEvent(ev("session.tool.failed", { id: "c1", error: { message: "denied" } }))).toEqual({
      type: "tool.updated",
      callId: "c1",
      status: "failed",
      detail: "denied",
    })
  })

  it("maps boundaries, retry and compaction", () => {
    expect(toHarnessEvent(ev("session.text.ended", {}))).toEqual({ type: "message.completed" })
    expect(toHarnessEvent(ev("session.reasoning.ended", {}))).toEqual({ type: "reasoning.completed" })
    expect(toHarnessEvent(ev("session.retry.scheduled", { attempt: 2 }))).toMatchObject({
      text: "Retrying (attempt 2)",
    })
    expect(toHarnessEvent(ev("session.compaction.started", {}))).toMatchObject({ key: "compaction" })
    expect(toHarnessEvent(ev("session.compaction.failed", { error: { message: "boom" } }))).toMatchObject({
      text: "boom",
    })
  })

  it("ignores unknown and malformed frames", () => {
    expect(toHarnessEvent(ev("session.tool.called", {}))).toBeNull()
    expect(toHarnessEvent(ev("session.unknown", {}))).toBeNull()
    expect(toHarnessEvent("x")).toBeNull()
  })
})
