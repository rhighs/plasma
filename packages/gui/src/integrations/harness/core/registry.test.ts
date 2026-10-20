import { afterEach, describe, expect, it, vi } from "vitest"
import { HARNESSES, type HarnessId } from "../../../features/sessions/model/session"
import {
  bindHarnessSession,
  cancelHarnessTurn,
  canCompactHarnessContext,
  canRunHarnessTextPrompt,
  runHarnessTextPrompt,
  canRewindHarnessLastTurn,
  compactHarnessContext,
  deleteHarnessSession,
  forgetHarnessSession,
  getHarness,
  isLiveHarness,
  listHarnesses,
  registerHarness,
  registerServerHarness,
  sendHarnessTurn,
  type HarnessAdapter,
} from "./registry"
import type { SendTurnInput, SteerTurnInput } from "./types"
import { registerBuiltinHarnesses } from "./register"

function stub(id: HarnessId, extra: Partial<HarnessAdapter> = {}): HarnessAdapter {
  return {
    id,
    live: true,
    async sendTurn(_input: SendTurnInput) {},
    async steerTurn(_input: SteerTurnInput) {},
    async cancelTurn() {},
    respondApproval() {},
    async stopSession() {},
    async forgetSession() {},
    bindSession() {},
    ...extra,
  }
}

describe("harness registry", () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it("tracks live adapters", () => {
    registerHarness(stub("supercode"))
    expect(isLiveHarness("supercode")).toBe(true)
    expect(listHarnesses().map((a) => a.id)).toEqual(["supercode"])
  })

  it("keeps unmarked external sessions out of every local adapter path", async () => {
    registerHarness(stub("supercode"))
    expect(() => registerHarness(stub("claude"))).toThrow("must be registered as a server-owned harness")
    expect(() => registerServerHarness("claude", stub("claude"))).toThrow("Supercode server bridge")
    expect(isLiveHarness("claude")).toBe(false)
    expect(isLiveHarness("codex")).toBe(false)
    expect(isLiveHarness("claude", "codex")).toBe(false)
    expect(getHarness("claude")).toBeUndefined()
    expect(() => bindHarnessSession("claude", "legacy", "old_thread", "/repo")).toThrow("read-only")
    await expect(
      sendHarnessTurn({
        harness: "codex",
        sessionId: "legacy",
        cwd: "/repo",
        model: "codex:gpt-5.4",
        runtimeMode: "supervised",
        text: "Resume this old thread",
        onEvent: () => undefined,
      }),
    ).rejects.toThrow("read-only")
  })

  it("announces readiness when the provider accepts, while preserving the caller's acceptance callback", async () => {
    let accepted!: () => void
    let finish!: () => void
    registerHarness(
      stub("supercode", {
        async sendTurn(input) {
          accepted = () => input.onAccepted?.()
          await new Promise<void>((resolve) => {
            finish = resolve
          })
        },
      }),
    )
    const onEvent = vi.fn()
    const onAccepted = vi.fn()
    const sending = sendHarnessTurn({
      harness: "supercode",
      sessionId: "readiness",
      cwd: "/tmp",
      model: "supercode:default",
      runtimeMode: "supervised",
      text: "Hello",
      onEvent,
      onAccepted,
    })
    await vi.waitFor(() => expect(accepted).toBeDefined())
    expect(onEvent).not.toHaveBeenCalled()
    accepted()
    expect(onEvent).toHaveBeenCalledExactlyOnceWith({ type: "turn.ready" })
    expect(onAccepted).toHaveBeenCalledOnce()
    finish()
    await sending
  })

  it("routes marked create, restore, and handoff sessions through the server adapter", async () => {
    const serverCodex = vi.fn(async () => undefined)
    const serverBind = vi.fn()
    const serverCancel = vi.fn(async () => undefined)
    registerServerHarness(
      "codex",
      stub("supercode", {
        sendTurn: serverCodex,
        bindSession: serverBind,
        cancelTurn: serverCancel,
      }),
    )

    await sendHarnessTurn({
      harness: "codex",
      serverHarnessProvider: "codex",
      sessionId: "server-codex",
      cwd: "/repo",
      model: "codex:gpt-5.4",
      runtimeMode: "supervised",
      text: "Create on the server",
      onEvent: () => undefined,
    })
    expect(serverCodex).toHaveBeenCalledOnce()

    bindHarnessSession("codex", "restored-server-codex", "harness_1", "/repo", [], "codex")
    await cancelHarnessTurn("codex", "restored-server-codex")
    expect(serverBind).toHaveBeenCalledWith("restored-server-codex", "harness_1", "/repo")
    expect(serverCancel).toHaveBeenCalledWith("restored-server-codex")

    await expect(
      sendHarnessTurn({
        harness: "claude",
        sessionId: "server-codex",
        cwd: "/repo",
        model: "claude:sonnet",
        runtimeMode: "supervised",
        text: "Continue with legacy Claude",
        onEvent: () => undefined,
      }),
    ).rejects.toThrow("read-only")
    await cancelHarnessTurn("codex", "server-codex")
    expect(serverCancel).toHaveBeenCalledWith("server-codex")
  })

  it("deletes an explicitly server-owned session through its server bridge", async () => {
    const deleteSession = vi.fn(async () => undefined)
    registerServerHarness("codex", stub("supercode", { deleteSession }))
    bindHarnessSession("codex", "delete-server", "server_1", "/repo", [], "codex")

    await deleteHarnessSession({
      harness: "codex",
      sessionId: "delete-server",
      providerSessionId: "server_1",
    })

    expect(deleteSession).toHaveBeenCalledExactlyOnceWith("delete-server")
  })

  it("keeps local detachment separate from server deletion", async () => {
    const deleteSession = vi.fn(async () => undefined)
    const forgetSession = vi.fn(async () => undefined)
    registerHarness(stub("supercode", { deleteSession, forgetSession }))
    bindHarnessSession("supercode", "local-detach", "session_1", "/repo")

    await deleteHarnessSession({ harness: "supercode", sessionId: "local-detach" })
    await forgetHarnessSession("supercode", "local-detach")

    expect(deleteSession).not.toHaveBeenCalled()
    expect(forgetSession).toHaveBeenCalledExactlyOnceWith("local-detach")
  })

  it("allows an empty, never-admitted server draft to be deleted locally", async () => {
    const deleteSession = vi.fn(async () => undefined)
    registerServerHarness("claude", stub("supercode", { deleteSession }))

    await deleteHarnessSession({
      harness: "claude",
      sessionId: "empty-draft",
      serverHarnessProvider: "claude",
      neverAdmitted: true,
    })

    expect(deleteSession).not.toHaveBeenCalled()
  })

  it("fails closed for any server session without a persisted server id", async () => {
    const deleteSession = vi.fn(async () => undefined)
    registerServerHarness("claude", stub("supercode", { deleteSession }))
    bindHarnessSession("claude", "unpersisted-server", "server_2", "/repo", [], "claude")

    await expect(
      deleteHarnessSession({
        harness: "claude",
        sessionId: "unpersisted-server",
        serverHarnessProvider: "claude",
        neverAdmitted: true,
      }),
    ).rejects.toThrow("not bound for deletion")

    expect(deleteSession).not.toHaveBeenCalled()
  })

  it("refuses local deletion when an explicit server session cannot be controlled", async () => {
    registerServerHarness("claude", stub("supercode", { deleteSession: undefined }))

    await expect(
      deleteHarnessSession({
        harness: "claude",
        sessionId: "unbound-server",
        serverHarnessProvider: "claude",
        providerSessionId: "server_2",
      }),
    ).rejects.toThrow("deletion bridge")
  })

  it("advertises isolated text prompt support by harness", () => {
    registerBuiltinHarnesses()
    expect(Object.fromEntries(HARNESSES.map((id) => [id, canRunHarnessTextPrompt(id)]))).toEqual({
      supercode: true,
      claude: false,
      codex: false,
    })
  })

  it("exposes the server compaction support matrix", () => {
    registerBuiltinHarnesses()
    expect(Object.fromEntries(HARNESSES.map((id) => [id, canCompactHarnessContext(id)]))).toEqual({
      supercode: true,
      claude: false,
      codex: false,
    })
  })
  it("advertises and dispatches compaction only when an adapter supports it", async () => {
    const compactContext = vi.fn(async () => undefined)
    registerHarness(stub("supercode", { compactContext }))

    expect(canCompactHarnessContext("supercode")).toBe(true)
    expect(canCompactHarnessContext("claude")).toBe(false)

    await compactHarnessContext({
      harness: "supercode",
      sessionId: "compact-1",
      cwd: "/tmp",
      model: "supercode:default",
      runtimeMode: "supervised",
      onEvent: () => undefined,
    })

    expect(compactContext).toHaveBeenCalledOnce()
    await expect(
      compactHarnessContext({
        harness: "claude",
        sessionId: "compact-2",
        cwd: "/tmp",
        model: "claude:sonnet",
        runtimeMode: "supervised",
        onEvent: () => undefined,
      }),
    ).rejects.toThrow("read-only")
  })
  it("cancels an isolated text prompt through the adapter lifecycle", async () => {
    const runTextPrompt = vi.fn(() => new Promise<string>(() => undefined))
    registerHarness(stub("supercode", { runTextPrompt }))
    const controller = new AbortController()
    const request = runHarnessTextPrompt({
      harness: "supercode",
      cwd: "/tmp",
      prompt: "read-only question",
      signal: controller.signal,
    })

    controller.abort()

    await expect(request).rejects.toThrow("By-the-way request cancelled")
    expect(runTextPrompt).toHaveBeenCalledOnce()
  })

  it("exposes the edit-last-turn support matrix", async () => {
    registerBuiltinHarnesses()
    expect(Object.fromEntries(HARNESSES.map((id) => [id, canRewindHarnessLastTurn(id)]))).toEqual({
      supercode: false,
      claude: false,
      codex: false,
    })
  })

  /**
   * The registry is the seam the trim deletes providers through: the union of
   * harness ids, the ordered list the model layer uses, and the built-in
   * registration must name the same set, or a removal has silently left a
   * dangling reference behind.
   */
  it("registers exactly the expected provider set", async () => {
    registerBuiltinHarnesses()
    expect([...HARNESSES].sort()).toEqual(["claude", "codex", "supercode"])
    // The desktop map owns only generic Supercode. External provider names
    // resolve only through the separate, explicitly marked server bridge.
    expect(
      listHarnesses()
        .map((adapter) => adapter.id)
        .filter((id) => HARNESSES.includes(id))
        .sort(),
    ).toEqual(["supercode"])
    expect(isLiveHarness("supercode")).toBe(true)
    expect(getHarness("supercode")).toBeDefined()
    expect(isLiveHarness("claude")).toBe(false)
    expect(isLiveHarness("codex")).toBe(false)
    expect(isLiveHarness("claude", "claude")).toBe(true)
    expect(isLiveHarness("codex", "codex")).toBe(true)
    const supercode = getHarness("supercode")!
    expect(supercode.canSteer).toBeUndefined()
    expect(supercode.bindSession).toBeTypeOf("function")
  })

  it("serializes provider-state operations per session", async () => {
    const order: string[] = []
    let releaseFirst!: () => void
    let markFirstStarted!: () => void
    const firstStarted = new Promise<void>((resolve) => {
      markFirstStarted = resolve
    })
    const firstGate = new Promise<void>((resolve) => {
      releaseFirst = resolve
    })
    const compactContext = vi.fn(async (input: { sessionId: string }) => {
      order.push(`start:${input.sessionId}`)
      if (input.sessionId === "s1") {
        markFirstStarted()
        await firstGate
      }
      order.push(`end:${input.sessionId}`)
    })
    registerHarness(stub("supercode", { compactContext }))

    const compact1 = compactHarnessContext({
      harness: "supercode",
      sessionId: "s1",
      cwd: "/tmp",
      model: "supercode:default",
      runtimeMode: "supervised",
      onEvent: () => undefined,
    })
    await firstStarted
    const compact2 = compactHarnessContext({
      harness: "supercode",
      sessionId: "s1",
      cwd: "/tmp",
      model: "supercode:default",
      runtimeMode: "supervised",
      onEvent: () => undefined,
    })
    const independent = compactHarnessContext({
      harness: "supercode",
      sessionId: "s2",
      cwd: "/tmp",
      model: "supercode:default",
      runtimeMode: "supervised",
      onEvent: () => undefined,
    })

    await independent
    expect(order).toEqual(["start:s1", "start:s2", "end:s2"])
    releaseFirst()
    await Promise.all([compact1, compact2])
    expect(order).toEqual(["start:s1", "start:s2", "end:s2", "end:s1", "start:s1", "end:s1"])
  })

  it("binds a restored session and forwards its task panels", () => {
    const bindSession = vi.fn()
    const restoreTaskLists = vi.fn()
    registerHarness(stub("supercode", { bindSession, restoreTaskLists }))
    const taskList = {
      key: "supercode-tasks",
      items: [{ id: "1", text: "Write tests", status: "pending" as const }],
    }

    bindHarnessSession("supercode", "s1", "sess_1", "/repo", [
      { id: "b1", role: "user", text: "go" },
      { id: "b2", role: "tasks", text: "Write tests", taskList },
    ])
    bindHarnessSession("supercode", "s2", "sess_2", "/repo")

    expect(bindSession).toHaveBeenCalledWith(
      "s1",
      "sess_1",
      "/repo",
      expect.arrayContaining([{ id: "b1", role: "user", text: "go" }]),
    )
    expect(bindSession).toHaveBeenCalledWith("s2", "sess_2", "/repo")
    expect(restoreTaskLists).toHaveBeenCalledTimes(1)
    expect(restoreTaskLists).toHaveBeenCalledWith("s1", [taskList])
  })
})
