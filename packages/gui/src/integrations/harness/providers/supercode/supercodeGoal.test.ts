import { describe, expect, it, vi } from "vitest"
import type { SessionMetadata } from "@supercode/client"
import { createSupercodeAdapter } from "./supercodeAdapter"
import type { SupercodeTransport } from "./supercodeTransport"

function serverTransport(initial: SessionMetadata = {}) {
  let metadata = initial
  const updateMetadata = vi.fn(async (input: { sessionID: string; metadata: SessionMetadata }) => {
    metadata = input.metadata
  })
  const synthetic = vi.fn(async () => undefined)
  const transport = {
    status: () => "connected",
    connect: async () => "connected",
    sessionMetadata: async () => metadata,
    updateMetadata,
    synthetic,
  } as unknown as SupercodeTransport
  return { transport, get: () => metadata, updateMetadata, synthetic }
}

describe("supercode adapter /goal", () => {
  it("sets a goal, keeps other metadata, and starts work", async () => {
    const srv = serverTransport({ theme: "dark" })
    const adapter = createSupercodeAdapter(srv.transport)
    adapter.bindSession("t1", "sc_1", "/repo")
    expect(await adapter.runGoal?.("t1", { kind: "set", text: "ship it" })).toBe("Goal set.")
    expect(srv.get()).toEqual({ theme: "dark", goal: { text: "ship it", status: "active" } })
    expect(srv.synthetic).toHaveBeenCalledWith(
      expect.objectContaining({ sessionID: "sc_1", metadata: { goal: "start" } }),
    )
  })

  it("restores the goal after a reconnect and applies pause, resume, complete and clear", async () => {
    const srv = serverTransport({ goal: { text: "g", status: "active", acceptance: ["a"] } })
    const adapter = createSupercodeAdapter(srv.transport)
    adapter.bindSession("t1", "sc_1", "/repo")
    expect(await adapter.runGoal?.("t1", { kind: "view" })).toBe("Goal [active]: g\n- a: no evidence yet")
    await adapter.runGoal?.("t1", { kind: "pause" })
    expect(srv.get().goal).toMatchObject({ status: "paused", acceptance: ["a"] })
    await expect(adapter.runGoal?.("t1", { kind: "pause" })).rejects.toThrow("already paused")
    await adapter.runGoal?.("t1", { kind: "resume" })
    await adapter.runGoal?.("t1", { kind: "complete" })
    expect(srv.get().goal).toMatchObject({ status: "completed" })
    await expect(adapter.runGoal?.("t1", { kind: "complete" })).rejects.toThrow("already completed")
    await adapter.runGoal?.("t1", { kind: "clear" })
    expect(srv.get()).toEqual({})
    await expect(adapter.runGoal?.("t1", { kind: "resume" })).rejects.toThrow("no goal")
    expect(srv.synthetic).not.toHaveBeenCalled()
  })

  it("rejects when no session is bound or the server is not connected", async () => {
    const srv = serverTransport()
    const adapter = createSupercodeAdapter(srv.transport)
    await expect(adapter.runGoal?.("t1", { kind: "view" })).rejects.toThrow("Send a message first")
    const down = createSupercodeAdapter({ ...srv.transport, connect: async () => "unavailable" })
    down.bindSession("t1", "sc_1", "/repo")
    await expect(down.runGoal?.("t1", { kind: "set", text: "x" })).rejects.toThrow("No Supercode server")
    expect(srv.updateMetadata).not.toHaveBeenCalled()
  })
})
