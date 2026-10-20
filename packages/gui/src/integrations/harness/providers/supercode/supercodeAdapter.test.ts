import { describe, expect, it, vi } from "vitest"
import { createSupercodeAdapter, createSupercodeHarnessAdapter } from "./supercodeAdapter"
import type {
  SupercodeHarnessDetail,
  SupercodeHarnessLogEntry,
  SupercodeHarnessSnapshot,
  SupercodeTransport,
} from "./supercodeTransport"
import { modelsFromCatalog } from "./supercodeCatalog"
import { sameSupercodeEndpoint, supercodeAuthorization } from "./supercodeEndpoint"
import { serverHarnessPresentationRequestID } from "./serverHarnessInteraction"
import type { HarnessEvent } from "../../core/types"

const HARNESS_DETAIL: SupercodeHarnessDetail = {
  snapshot: {
    sessionID: "harness_1",
    provider: "codex",
    lifecycle: "ready",
    freshness: "fresh",
    interactions: [],
    work: [],
    transcript: [],
  },
  capability: {
    provider: "codex",
    readiness: { state: "ready" },
    lifecycle: "ready",
    freshness: "fresh",
    actions: {
      submit: true,
      interrupt: true,
      respond: true,
      recover: false,
      retry: false,
      newRun: true,
    },
  },
}

/** A stub transport: the adapter is exercised without a live server. */
function stubTransport(overrides: Partial<SupercodeTransport> = {}): SupercodeTransport {
  const events = new Map<string, (event: HarnessEvent) => void>()
  const settle = new Map<string, (() => void) | undefined>()
  const harnessEvents = new Map<string, (entry: SupercodeHarnessLogEntry) => void>()
  const harnessSnapshots = new Map<string, (snapshot: SupercodeHarnessSnapshot) => void>()
  const harnessRuns = new Map<string, string>()
  const base: SupercodeTransport = {
    status: () => "connected",
    connect: async () => "connected",
    disconnect: async () => undefined,
    catalog: async () => ({ providers: [], models: [] }),
    createSession: async () => ({ id: "sc_1" }),
    deleteSession: vi.fn(async () => undefined),
    prompt: vi.fn(async () => undefined),
    interrupt: vi.fn(async () => undefined),
    permissions: async () => [],
    reply: vi.fn(async () => undefined),
    follow: async (sessionID, signal, onEvent, onSettled) => {
      events.set(sessionID, onEvent)
      settle.set(sessionID, onSettled)
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }))
    },
    harnessCapabilities: async () => [HARNESS_DETAIL.capability],
    harnessConfig: async () => ({ default: "codex" }),
    listHarnessSessions: async () => ({ sessions: [], sessionIDs: [] }),
    createHarnessSession: async () => HARNESS_DETAIL,
    harnessDetail: async () => HARNESS_DETAIL,
    harnessSnapshot: async () => HARNESS_DETAIL.snapshot,
    harnessLog: async () => [],
    runHarness: async (input) => ({ id: "hrun_1", launchID: "hlaunch_1", text: input.text, dispatch: "admitted" }),
    steerHarness: async () => ({ accepted: true }),
    interruptHarness: async () => ({ interrupted: true }),
    respondHarnessInteraction: async () => ({
      id: "hint_1",
      runID: "hrun_1",
      kind: "approval",
      prompt: "Continue?",
      status: "settled",
      outcome: "accepted",
    }),
    recoverHarnessSession: async () => HARNESS_DETAIL,
    followHarness: async ({ sessionID, signal, onSnapshot, onEvent }) => {
      onSnapshot?.(HARNESS_DETAIL.snapshot)
      harnessSnapshots.set(sessionID, (snapshot) => onSnapshot?.(snapshot))
      harnessEvents.set(sessionID, onEvent)
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }))
    },
  }
  const transport = { ...base, ...overrides }
  const runHarness = transport.runHarness
  transport.runHarness = async (input) => {
    if (input.id) harnessRuns.set(input.sessionID, input.id)
    return runHarness(input)
  }
  return Object.assign(transport, {
    emit: (sessionID: string, event: HarnessEvent) => events.get(sessionID)?.(event),
    settle: (sessionID: string) => settle.get(sessionID)?.(),
    emitHarness: (sessionID: string, entry: SupercodeHarnessLogEntry) => harnessEvents.get(sessionID)?.(entry),
    emitHarnessSnapshot: (sessionID: string, snapshot: SupercodeHarnessSnapshot) =>
      harnessSnapshots.get(sessionID)?.(snapshot),
    settleHarness: (sessionID: string) => {
      const runID = harnessRuns.get(sessionID)
      if (!runID) return
      harnessEvents.get(sessionID)?.(
        harnessLog(0, {
          type: "harness.run.terminalized",
          data: { sessionID, runID, status: "succeeded" },
        }),
      )
    },
  })
}

function turn(text: string, onEvent: (event: HarnessEvent) => void) {
  return {
    sessionId: "thread-1",
    cwd: "/repo",
    model: "supercode:default",
    runtimeMode: "supervised" as const,
    text,
    onEvent,
  }
}

describe("supercode adapter", () => {
  it("creates a server session on the first turn and prompts it", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_1" }))
    const prompt = vi.fn(async () => undefined)
    const transport = stubTransport({ createSession, prompt })
    const adapter = createSupercodeAdapter(transport)
    const onAccepted = vi.fn()
    const sending = adapter.sendTurn({ ...turn("hello", () => undefined), onAccepted })

    await vi.waitFor(() => expect(prompt).toHaveBeenCalled())
    expect(createSession).toHaveBeenCalledWith({
      title: "hello",
      directory: "/repo",
      model: undefined,
    })
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_1", text: "hello", id: undefined })
    expect(onAccepted).toHaveBeenCalledOnce()
    // The turn is still pending: the server owns execution until it settles.
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
  })

  it("reuses the bound session instead of creating another", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_1" }))
    const prompt = vi.fn(async () => undefined)
    const transport = stubTransport({ createSession, prompt })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread-1", "sc_existing", "/repo")
    const sending = adapter.sendTurn(turn("again", () => undefined))
    await vi.waitFor(() => expect(prompt).toHaveBeenCalled())

    expect(createSession).not.toHaveBeenCalled()
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_existing", text: "again", id: undefined })
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_existing")
    await sending
  })

  it("refuses to fabricate work when no server is connected", async () => {
    const adapter = createSupercodeAdapter(
      stubTransport({ connect: async () => "unavailable", prompt: vi.fn(async () => undefined) }),
    )
    await expect(adapter.sendTurn(turn("hello", () => undefined))).rejects.toThrow("No Supercode server is connected")
  })

  it("maps approvals onto server replay decisions and stops through interrupt", async () => {
    const reply = vi.fn(async () => undefined)
    const interrupt = vi.fn(async () => undefined)
    const adapter = createSupercodeAdapter(stubTransport({ reply, interrupt }))

    adapter.bindSession("thread-1", "sc_1", "/repo")
    adapter.respondApproval("thread-1", 7, "allow")
    adapter.respondApproval("thread-1", 8, "deny")
    await adapter.cancelTurn("thread-1")

    expect(reply).toHaveBeenNthCalledWith(1, { sessionID: "sc_1", requestID: "7", decision: "once" })
    expect(reply).toHaveBeenNthCalledWith(2, { sessionID: "sc_1", requestID: "8", decision: "reject" })
    expect(interrupt).toHaveBeenCalledWith("sc_1")
  })

  it("uses the explicit server harness bridge without changing generic Supercode sessions", async () => {
    const createHarnessSession = vi.fn(async () => HARNESS_DETAIL)
    const runHarness = vi.fn(async (input: { sessionID: string; text: string; id?: string }) => ({
      id: "hrun_1",
      launchID: "hlaunch_1",
      text: input.text,
      dispatch: "admitted" as const,
    }))
    const steerHarness = vi.fn(async () => ({ accepted: true }))
    const createSession = vi.fn(async () => ({ id: "native_should_not_be_used" }))
    const transport = stubTransport({ createHarnessSession, runHarness, steerHarness, createSession })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const received: HarnessEvent[] = []
    const emitHarness = (
      transport as unknown as {
        emitHarness(sessionID: string, entry: SupercodeHarnessLogEntry): void
      }
    ).emitHarness
    const settleHarness = (transport as unknown as { settleHarness(sessionID: string): void }).settleHarness

    const sending = adapter.sendTurn(turn("server-owned", (event) => received.push(event)))
    await vi.waitFor(() => expect(runHarness).toHaveBeenCalled())

    expect(createSession).not.toHaveBeenCalled()
    expect(createHarnessSession).toHaveBeenCalledWith({
      provider: "codex",
      title: "server-owned",
      directory: "/repo",
    })
    expect(runHarness).toHaveBeenCalledWith({
      sessionID: "harness_1",
      text: "server-owned",
      id: expect.stringMatching(/^hrun_/),
    })
    await adapter.steerTurn({
      sessionId: "thread-1",
      cwd: "/repo",
      model: "supercode:default",
      text: "keep going",
    })
    expect(steerHarness).toHaveBeenCalledWith({
      sessionID: "harness_1",
      text: "keep going",
      id: runHarness.mock.calls[0][0].id,
    })

    emitHarness(
      "harness_1",
      harnessLog(1, {
        type: "harness.transcript.appended",
        data: {
          sessionID: "harness_1",
          transcript: { runID: "hrun_1", ordinal: 0, kind: "output", text: "hello" },
        },
      }),
    )
    expect(received).toContainEqual({ type: "message.delta", text: "hello" })

    settleHarness("harness_1")
    await sending
  })

  it("uses the server action matrix instead of advertising or submitting an unqualified steer", async () => {
    const steerHarness = vi.fn(async () => ({ accepted: true }))
    const harnessDetail = vi.fn(async () => ({
      ...HARNESS_DETAIL,
      snapshot: { ...HARNESS_DETAIL.snapshot, lifecycle: "running" as const },
      capability: {
        ...HARNESS_DETAIL.capability,
        lifecycle: "running" as const,
        actions: { ...HARNESS_DETAIL.capability.actions, submit: false },
      },
    }))
    const adapter = createSupercodeAdapter(stubTransport({ harnessDetail, steerHarness }), { harnessProvider: "codex" })

    adapter.bindSession("thread-1", "harness_1", "/repo")
    expect(adapter.canSteer).toBe(false)
    await adapter.steerTurn({
      sessionId: "thread-1",
      cwd: "/repo",
      model: "supercode:default",
      text: "keep going",
    })

    expect(harnessDetail).toHaveBeenCalledWith("harness_1")
    expect(steerHarness).not.toHaveBeenCalled()
  })

  it("destructively removes the bound server harness session before detaching it", async () => {
    const deleteSession = vi.fn(async () => undefined)
    const interruptHarness = vi.fn(async () => ({ interrupted: true }))
    const adapter = createSupercodeHarnessAdapter(stubTransport({ deleteSession, interruptHarness }), "codex")
    adapter.bindSession("thread-1", "harness_1", "/repo")

    await adapter.deleteSession("thread-1")
    await adapter.cancelTurn("thread-1")

    expect(deleteSession).toHaveBeenCalledWith("harness_1")
    expect(interruptHarness).not.toHaveBeenCalled()
  })

  it("keeps the local harness binding when destructive server removal fails", async () => {
    const deleteSession = vi.fn(async () => {
      throw new Error("server deletion failed")
    })
    const interruptHarness = vi.fn(async () => ({ interrupted: true }))
    const adapter = createSupercodeHarnessAdapter(stubTransport({ deleteSession, interruptHarness }), "codex")
    adapter.bindSession("thread-1", "harness_1", "/repo")

    await expect(adapter.deleteSession("thread-1")).rejects.toThrow("server deletion failed")
    await adapter.cancelTurn("thread-1")

    expect(interruptHarness).toHaveBeenCalledWith("harness_1")
  })

  it("reuses a client run id when an ambiguous submit is retried", async () => {
    const runHarness = vi
      .fn()
      .mockRejectedValueOnce(new Error("response lost after admission"))
      .mockImplementation(async (input: { sessionID: string; text: string; id?: string }) => ({
        id: input.id ?? "hrun_missing",
        launchID: "hlaunch_1",
        text: input.text,
        dispatch: "admitted" as const,
      }))
    const transport = stubTransport({ runHarness })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const emitHarnessSnapshot = (
      transport as unknown as {
        emitHarnessSnapshot(sessionID: string, snapshot: SupercodeHarnessSnapshot): void
      }
    ).emitHarnessSnapshot

    await expect(adapter.sendTurn(turn("retry this", () => undefined))).rejects.toThrow("response lost after admission")

    const retried = adapter.sendTurn(turn("retry this", () => undefined))
    try {
      await vi.waitFor(() => expect(runHarness).toHaveBeenCalledTimes(2))
      const first = runHarness.mock.calls[0][0]
      const second = runHarness.mock.calls[1][0]
      if (!first.id || !second.id) throw new Error("Expected client-supplied harness run ids")
      expect(first.id).toMatch(/^hrun_/)
      expect(second.id).toBe(first.id)

      let completed = false
      void retried.then(() => {
        completed = true
      })
      emitHarnessSnapshot("harness_1", {
        ...HARNESS_DETAIL.snapshot,
        run: {
          id: second.id,
          launchID: "hlaunch_1",
          text: "retry this",
          dispatch: "acknowledged",
          status: "succeeded",
        },
      })
      await vi.waitFor(() => expect(completed).toBe(true))
    } finally {
      await adapter.stopSession("thread-1")
      await retried
    }
  })

  it("does not settle a new submit from an older terminal snapshot, but settles its recovery snapshot", async () => {
    const runHarness = vi.fn(async (input: { sessionID: string; text: string; id?: string }) => ({
      id: input.id ?? "hrun_missing",
      launchID: "hlaunch_1",
      text: input.text,
      dispatch: "admitted" as const,
    }))
    const transport = stubTransport({ runHarness })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const emitHarnessSnapshot = (
      transport as unknown as {
        emitHarnessSnapshot(sessionID: string, snapshot: SupercodeHarnessSnapshot): void
      }
    ).emitHarnessSnapshot
    const sending = adapter.sendTurn(turn("new work", () => undefined))

    try {
      await vi.waitFor(() => expect(runHarness).toHaveBeenCalledOnce())
      const run = runHarness.mock.calls[0][0]
      if (!run.id) throw new Error("Expected a client-supplied harness run id")
      let completed = false
      void sending.then(() => {
        completed = true
      })

      emitHarnessSnapshot("harness_1", {
        ...HARNESS_DETAIL.snapshot,
        run: {
          id: "hrun_previous",
          launchID: "hlaunch_previous",
          text: "older work",
          dispatch: "acknowledged",
          status: "succeeded",
        },
      })
      expect(completed).toBe(false)

      emitHarnessSnapshot("harness_1", {
        ...HARNESS_DETAIL.snapshot,
        lifecycle: "recovery-required",
        recoveryReason: "server restart",
        launch: { id: "hlaunch_1", provider: "codex", status: "recovery-required" },
        run: {
          id: run.id,
          launchID: "hlaunch_1",
          text: "new work",
          dispatch: "acknowledged",
          status: "succeeded",
        },
      })
      await vi.waitFor(() => expect(completed).toBe(true))
    } finally {
      await adapter.stopSession("thread-1")
      await sending
    }
  })

  it("reports reconciliation failures while it keeps waiting for server activity", async () => {
    const followHarness = async ({
      signal,
      onSnapshot,
      onReconciliationError,
    }: Parameters<SupercodeTransport["followHarness"]>[0]) => {
      onSnapshot?.(HARNESS_DETAIL.snapshot)
      onReconciliationError?.()
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }))
    }
    const adapter = createSupercodeAdapter(stubTransport({ followHarness }), { harnessProvider: "codex" })
    const events: HarnessEvent[] = []
    const sending = adapter.sendTurn(turn("reconnect", (event) => events.push(event)))

    try {
      await vi.waitFor(() =>
        expect(events).toContainEqual({
          type: "status",
          key: "harness.replay",
          text: "Harness activity updates failed; retrying reconciliation.",
        }),
      )
    } finally {
      await adapter.stopSession("thread-1")
      await sending
    }
  })

  it("does not duplicate a pending interaction when a snapshot is replayed", async () => {
    const runHarness = vi.fn(async (input: { sessionID: string; text: string; id?: string }) => ({
      id: input.id ?? "hrun_missing",
      launchID: "hlaunch_1",
      text: input.text,
      dispatch: "admitted" as const,
    }))
    const transport = stubTransport({ runHarness })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const events: HarnessEvent[] = []
    const emitHarnessSnapshot = (
      transport as unknown as {
        emitHarnessSnapshot(sessionID: string, snapshot: SupercodeHarnessSnapshot): void
      }
    ).emitHarnessSnapshot
    const sending = adapter.sendTurn(turn("need approval", (event) => events.push(event)))

    try {
      await vi.waitFor(() => expect(runHarness).toHaveBeenCalledOnce())
      const run = runHarness.mock.calls[0][0]
      if (!run.id) throw new Error("Expected a client-supplied harness run id")
      const replay = {
        ...HARNESS_DETAIL.snapshot,
        run: { id: run.id, launchID: "hlaunch_1", text: "need approval", dispatch: "acknowledged" as const },
        interactions: [
          {
            id: "hint_pending",
            runID: run.id,
            kind: "approval" as const,
            prompt: "Continue?",
            status: "pending" as const,
          },
        ],
      }

      emitHarnessSnapshot("harness_1", replay)
      emitHarnessSnapshot("harness_1", replay)

      expect(events.filter((event) => event.type === "approval.requested")).toHaveLength(1)
    } finally {
      await adapter.stopSession("thread-1")
      await sending
    }
  })

  it("answers a server harness interaction through its durable interaction id", async () => {
    const respondHarnessInteraction = vi.fn(async () => ({
      id: "hint_approval",
      runID: "hrun_1",
      kind: "approval" as const,
      prompt: "Continue?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const transport = stubTransport({ respondHarnessInteraction })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "claude" })
    const events: HarnessEvent[] = []
    const emitHarness = (
      transport as unknown as {
        emitHarness(sessionID: string, entry: SupercodeHarnessLogEntry): void
      }
    ).emitHarness
    const settleHarness = (transport as unknown as { settleHarness(sessionID: string): void }).settleHarness

    const sending = adapter.sendTurn(turn("need approval", (event) => events.push(event)))
    await vi.waitFor(() => expect(events.some((event) => event.type === "session.providerBound")).toBe(true))
    emitHarness(
      "harness_1",
      harnessLog(1, {
        type: "harness.interaction.requested",
        data: {
          sessionID: "harness_1",
          interaction: { id: "hint_approval", runID: "hrun_1", kind: "approval", prompt: "Continue?" },
        },
      }),
    )
    const approval = events.find((event) => event.type === "approval.requested")
    if (!approval || approval.type !== "approval.requested") throw new Error("Expected approval request")

    adapter.respondApproval("thread-1", approval.requestId, "allow")
    await vi.waitFor(() => expect(respondHarnessInteraction).toHaveBeenCalled())
    expect(respondHarnessInteraction).toHaveBeenCalledWith({
      sessionID: "harness_1",
      interactionID: "hint_approval",
      outcome: "accepted",
    })

    settleHarness("harness_1")
    await sending
  })

  it("does not answer an interaction when the latest server action matrix rejects responses", async () => {
    const respondHarnessInteraction = vi.fn(async () => ({
      id: "hint_disabled",
      runID: "hrun_1",
      kind: "approval" as const,
      prompt: "Continue?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const harnessDetail = vi.fn(async () => ({
      ...HARNESS_DETAIL,
      snapshot: {
        ...HARNESS_DETAIL.snapshot,
        lifecycle: "waiting" as const,
        interactions: [
          {
            id: "hint_disabled",
            runID: "hrun_1",
            kind: "approval" as const,
            prompt: "Continue?",
            status: "pending" as const,
          },
        ],
      },
      capability: {
        ...HARNESS_DETAIL.capability,
        lifecycle: "waiting" as const,
        actions: { ...HARNESS_DETAIL.capability.actions, respond: false },
      },
    }))
    const adapter = createSupercodeAdapter(stubTransport({ harnessDetail, respondHarnessInteraction }), {
      harnessProvider: "codex",
    })

    adapter.bindSession("thread-1", "harness_1", "/repo")
    adapter.respondApproval("thread-1", serverHarnessPresentationRequestID("hint_disabled"), "allow")

    await vi.waitFor(() => expect(harnessDetail).toHaveBeenCalledWith("harness_1"))
    expect(respondHarnessInteraction).not.toHaveBeenCalled()
  })

  it("maps a server question to text input and sends its answer", async () => {
    const respondHarnessInteraction = vi.fn(async () => ({
      id: "hint_question",
      runID: "hrun_1",
      kind: "question" as const,
      prompt: "Which target should I use?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const transport = stubTransport({ respondHarnessInteraction })
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const events: HarnessEvent[] = []
    const emitHarness = (
      transport as unknown as {
        emitHarness(sessionID: string, entry: SupercodeHarnessLogEntry): void
      }
    ).emitHarness
    const settleHarness = (transport as unknown as { settleHarness(sessionID: string): void }).settleHarness

    const sending = adapter.sendTurn(turn("need an answer", (event) => events.push(event)))
    await vi.waitFor(() => expect(events.some((event) => event.type === "session.providerBound")).toBe(true))
    emitHarness(
      "harness_1",
      harnessLog(1, {
        type: "harness.interaction.requested",
        data: {
          sessionID: "harness_1",
          interaction: {
            id: "hint_question",
            runID: "hrun_1",
            kind: "question",
            prompt: "Which target should I use?",
          },
        },
      }),
    )
    const question = events.find((event) => event.type === "question.asked")
    if (!question || question.type !== "question.asked") throw new Error("Expected question request")

    expect(question).toEqual({
      type: "question.asked",
      requestId: serverHarnessPresentationRequestID("hint_question"),
      title: "Which target should I use?",
      questions: [
        {
          id: "hint_question",
          prompt: "Which target should I use?",
          multiSelect: false,
          allowCustom: true,
          options: [],
        },
      ],
    })
    expect(events.some((event) => event.type === "approval.requested")).toBe(false)
    if (!adapter.respondQuestion) throw new Error("Expected question responder")

    adapter.respondQuestion("thread-1", question.requestId, {
      kind: "answered",
      answers: {},
      custom: { hint_question: "Use the public harness API." },
    })
    await vi.waitFor(() => expect(respondHarnessInteraction).toHaveBeenCalled())
    expect(respondHarnessInteraction).toHaveBeenCalledWith({
      sessionID: "harness_1",
      interactionID: "hint_question",
      outcome: "accepted",
      answer: "Use the public harness API.",
    })

    emitHarness(
      "harness_1",
      harnessLog(2, {
        type: "harness.interaction.settled",
        data: { sessionID: "harness_1", interactionID: "hint_question", outcome: "accepted" },
      }),
    )
    expect(events).toContainEqual({
      type: "question.resolved",
      requestId: question.requestId,
      decision: "answered",
    })

    settleHarness("harness_1")
    await sending
  })

  it("resolves a restored server interaction before answering it", async () => {
    const respondHarnessInteraction = vi.fn(async () => ({
      id: "hint_restored",
      runID: "hrun_1",
      kind: "approval" as const,
      prompt: "Continue?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const harnessDetail = vi.fn(async () => ({
      ...HARNESS_DETAIL,
      snapshot: {
        ...HARNESS_DETAIL.snapshot,
        interactions: [
          {
            id: "hint_restored",
            runID: "hrun_1",
            kind: "approval" as const,
            prompt: "Continue?",
            status: "pending" as const,
          },
        ],
      },
    }))
    const adapter = createSupercodeAdapter(stubTransport({ harnessDetail, respondHarnessInteraction }), {
      harnessProvider: "codex",
    })

    adapter.bindSession("server-thread", "harness_1", "/repo")
    adapter.respondApproval("server-thread", serverHarnessPresentationRequestID("hint_restored"), "allow")

    await vi.waitFor(() => expect(respondHarnessInteraction).toHaveBeenCalled())
    expect(respondHarnessInteraction).toHaveBeenCalledWith({
      sessionID: "harness_1",
      interactionID: "hint_restored",
      outcome: "accepted",
    })
  })

  it("answers a restored server question with text through its durable id", async () => {
    const respondHarnessInteraction = vi.fn(async () => ({
      id: "hint_restored_question",
      runID: "hrun_1",
      kind: "question" as const,
      prompt: "Which target should I use?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const harnessDetail = vi.fn(async () => ({
      ...HARNESS_DETAIL,
      snapshot: {
        ...HARNESS_DETAIL.snapshot,
        interactions: [
          {
            id: "hint_restored_question",
            runID: "hrun_1",
            kind: "question" as const,
            prompt: "Which target should I use?",
            status: "pending" as const,
          },
        ],
      },
    }))
    const adapter = createSupercodeAdapter(stubTransport({ harnessDetail, respondHarnessInteraction }), {
      harnessProvider: "codex",
    })

    adapter.bindSession("server-thread", "harness_1", "/repo")
    if (!adapter.respondQuestion) throw new Error("Expected question responder")
    adapter.respondQuestion("server-thread", serverHarnessPresentationRequestID("hint_restored_question"), {
      kind: "answered",
      answers: {},
      custom: { hint_restored_question: "Use the durable server session." },
    })

    await vi.waitFor(() => expect(respondHarnessInteraction).toHaveBeenCalled())
    expect(respondHarnessInteraction).toHaveBeenCalledWith({
      sessionID: "harness_1",
      interactionID: "hint_restored_question",
      outcome: "accepted",
      answer: "Use the durable server session.",
    })
  })

  it("replays an authoritative snapshot after a harness log gap", async () => {
    const transport = stubTransport()
    const adapter = createSupercodeAdapter(transport, { harnessProvider: "codex" })
    const received: HarnessEvent[] = []
    const emitHarnessSnapshot = (
      transport as unknown as {
        emitHarnessSnapshot(sessionID: string, snapshot: SupercodeHarnessSnapshot): void
      }
    ).emitHarnessSnapshot
    const emitHarness = (
      transport as unknown as {
        emitHarness(sessionID: string, entry: SupercodeHarnessLogEntry): void
      }
    ).emitHarness
    const settleHarness = (transport as unknown as { settleHarness(sessionID: string): void }).settleHarness

    const sending = adapter.sendTurn(turn("recover", (event) => received.push(event)))
    await vi.waitFor(() => expect(received.some((event) => event.type === "session.providerBound")).toBe(true))

    emitHarness(
      "harness_1",
      harnessLog(1, {
        type: "harness.transcript.appended",
        data: {
          sessionID: "harness_1",
          transcript: { runID: "hrun_1", ordinal: 0, kind: "output", text: "already streamed" },
        },
      }),
    )

    emitHarnessSnapshot("harness_1", {
      ...HARNESS_DETAIL.snapshot,
      transcript: [
        { runID: "hrun_1", ordinal: 0, kind: "output", text: "already streamed" },
        { runID: "hrun_1", ordinal: 1, kind: "output", text: "recovered output" },
      ],
    })

    expect(
      received.filter((event) => event.type === "message.delta" && event.text === "already streamed"),
    ).toHaveLength(1)
    expect(received).toContainEqual({ type: "message.delta", text: "recovered output" })
    settleHarness("harness_1")
    await sending
  })

  it("forwards followed server activity to the caller", async () => {
    const transport = stubTransport()
    const adapter = createSupercodeAdapter(transport)
    const received: HarnessEvent[] = []
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit

    const sending = adapter.sendTurn(turn("hello", (event) => received.push(event)))
    await vi.waitFor(() => expect(received.length).toBeGreaterThan(0))
    emit("sc_1", { type: "message.delta", text: "hi" })
    expect(received).toContainEqual({ type: "message.delta", text: "hi" })
    // providerBound is emitted first so the GUI can persist the server session id.
    expect(received[0]).toEqual({ type: "session.providerBound", providerSessionId: "sc_1" })

    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
  })

  it("runs a side question in a fresh server session and returns its text", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_btw" }))
    const prompt = vi.fn(async () => undefined)
    const transport = stubTransport({ createSession, prompt })
    const adapter = createSupercodeAdapter(transport)
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit
    const settle = (transport as unknown as { settle(sessionID: string): void }).settle

    const run = adapter.runTextPrompt
    if (!run) throw new Error("runTextPrompt is not implemented")
    const onThreadId = vi.fn()
    const running = run({ cwd: "/repo", prompt: "why is the sky blue?", onThreadId })

    await vi.waitFor(() => expect(prompt).toHaveBeenCalled())
    expect(createSession).toHaveBeenCalledWith({
      title: "why is the sky blue?",
      directory: "/repo",
      model: undefined,
    })
    expect(onThreadId).toHaveBeenCalledWith("sc_btw")

    emit("sc_btw", { type: "message.delta", text: "Because of " })
    emit("sc_btw", { type: "message.delta", text: "Rayleigh scattering." })
    settle("sc_btw")

    await expect(running).resolves.toBe("Because of Rayleigh scattering.")
  })

  it("continues an existing side-question thread instead of creating a session", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_new" }))
    const prompt = vi.fn(async () => undefined)
    const transport = stubTransport({ createSession, prompt })
    const adapter = createSupercodeAdapter(transport)
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit
    const settle = (transport as unknown as { settle(sessionID: string): void }).settle

    const run = adapter.runTextPrompt
    if (!run) throw new Error("runTextPrompt is not implemented")
    const running = run({ cwd: "/repo", prompt: "and again?", threadId: "sc_btw" })

    await vi.waitFor(() => expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_btw", text: "and again?" }))
    expect(createSession).not.toHaveBeenCalled()

    emit("sc_btw", { type: "message.delta", text: "ok" })
    settle("sc_btw")
    await expect(running).resolves.toBe("ok")
  })
})

describe("supercode catalog", () => {
  it("maps the server's providers and models into the UI catalog", () => {
    const models = modelsFromCatalog({
      providers: [{ id: "anthropic", name: "Anthropic", models: ["sonnet"] }],
      models: [{ id: "sonnet", name: "Sonnet", providerID: "anthropic" }],
    })
    expect(models).toEqual([
      {
        id: "supercode:anthropic/sonnet",
        harness: "supercode",
        name: "Sonnet",
        nativeId: "sonnet",
        provider: { id: "anthropic", name: "Anthropic" },
      },
    ])
  })
})

describe("supercode endpoint", () => {
  it("reads an explicit URL and password first", async () => {
    const { resolveSupercodeEndpoint } = await import("./supercodeEndpoint")
    const state = await resolveSupercodeEndpoint({
      getItem: (key) => (key === "supercode.supercodeServerUrl" ? "http://127.0.0.1:1234" : "secret"),
    })
    expect(state.source).toBe("explicit")
    expect(state.endpoint).toEqual({ url: "http://127.0.0.1:1234", password: "secret" })
  })

  it("reports the absent-server state instead of inventing an endpoint", async () => {
    const { resolveSupercodeEndpoint } = await import("./supercodeEndpoint")
    const state = await resolveSupercodeEndpoint({ getItem: () => null })
    expect(state).toEqual({ endpoint: null, source: "none" })
  })

  it("builds HTTP Basic headers for the server's fixed username", () => {
    expect(supercodeAuthorization({ url: "http://127.0.0.1:1", password: "p" })).toEqual({
      authorization: `Basic ${btoa("supercode:p")}`,
    })
    expect(sameSupercodeEndpoint(null, null)).toBe(true)
    expect(sameSupercodeEndpoint({ url: "a", password: "p" }, { url: "b", password: "p" })).toBe(false)
  })
})

function harnessLog(seq: number, event: SupercodeHarnessLogEntry["event"]): SupercodeHarnessLogEntry {
  return { seq, eventID: `event_${seq}`, event, created: 0 }
}
