import { describe, expect, it, vi } from "vitest"
import { newSession } from "../../../../features/sessions/model/session"
import type { SupercodeHarnessDiscovery, SupercodeHarnessSession } from "./supercodeTransport"
import { serverHarnessPresentationRequestID } from "./serverHarnessInteraction"
import {
  createServerHarnessRefreshLoop,
  createServerHarnessSynchronizer,
  preserveLiveServerHarnessSessions,
  reconcileServerHarnessSessions,
  SERVER_HARNESS_REFRESH_MS,
} from "./serverHarnessDiscovery"

function discovered(): SupercodeHarnessSession {
  return {
    id: "harness_1",
    provider: "codex",
    directory: "/repo",
    title: "Remote work",
    detail: {
      snapshot: {
        sessionID: "harness_1",
        provider: "codex",
        lifecycle: "running",
        freshness: "fresh",
        run: {
          id: "hrun_1",
          launchID: "hlaunch_1",
          text: "inspect this",
          dispatch: "acknowledged",
        },
        interactions: [
          {
            id: "hint_approval",
            runID: "hrun_1",
            kind: "approval",
            prompt: "Continue?",
            status: "pending",
          },
        ],
        work: [],
        transcript: [
          { runID: "hrun_1", ordinal: 0, kind: "input", text: "inspect this" },
          { runID: "hrun_1", ordinal: 1, kind: "reasoning", text: "Looking." },
          { runID: "hrun_1", ordinal: 2, kind: "output", text: "Here is what I found." },
        ],
        recoveryReason: "restart required",
      },
      capability: {
        provider: "codex",
        readiness: { state: "ready" },
        lifecycle: "running",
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
    },
  }
}

function discoveredQuestion(): SupercodeHarnessSession {
  const source = discovered()
  return {
    ...source,
    detail: {
      ...source.detail,
      snapshot: {
        ...source.detail.snapshot,
        interactions: [
          {
            id: "hint_question",
            runID: "hrun_1",
            kind: "question",
            prompt: "Which target should I use?",
            status: "pending",
          },
        ],
      },
    },
  }
}

function discovery(...sessions: SupercodeHarnessSession[]): SupercodeHarnessDiscovery {
  return { sessions, sessionIDs: sessions.map((session) => session.id) }
}

describe("server harness discovery", () => {
  it("uses one unscoped server pass so active work from every project is visible", async () => {
    const result = discovery(discovered())
    const listHarnessSessions = vi.fn(async () => result)
    const synchronizer = createServerHarnessSynchronizer({ listHarnessSessions })

    await expect(synchronizer.discover()).resolves.toEqual(result)
    expect(listHarnessSessions).toHaveBeenCalledWith(undefined)
  })

  it("uses the server session id and reconstructs its durable snapshot", () => {
    const result = reconcileServerHarnessSessions([], discovery(discovered()))
    const session = result.sessions[0]

    expect(session).toMatchObject({
      id: "harness_1",
      harness: "codex",
      serverHarnessProvider: "codex",
      providerSessionId: "harness_1",
      cwd: "/repo",
      title: "Remote work",
      busy: true,
      turnReady: true,
    })
    expect(session.blocks).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ role: "user", text: "inspect this", providerTurnId: "hrun_1" }),
        expect.objectContaining({ role: "reasoning", text: "Looking." }),
        expect.objectContaining({ role: "assistant", text: "Here is what I found." }),
        expect.objectContaining({ role: "approval", text: "Continue?" }),
        expect.objectContaining({ role: "system", text: "Recovery required: restart required" }),
      ]),
    )
    expect(result.bound).toEqual([session])
  })

  it("hydrates a durable server question as an answerable text prompt", () => {
    const result = reconcileServerHarnessSessions([], discovery(discoveredQuestion()))
    const session = result.sessions[0]

    expect(session?.pendingQuestion).toEqual({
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
    expect(session?.blocks.some((block) => block.role === "approval")).toBe(false)
  })

  it("does not expose server interactions as GUI controls when the action matrix rejects responses", () => {
    const approval = discovered()
    const question = discoveredQuestion()
    const disabled = (source: SupercodeHarnessSession): SupercodeHarnessSession => ({
      ...source,
      detail: {
        ...source.detail,
        capability: {
          ...source.detail.capability,
          actions: { ...source.detail.capability.actions, respond: false },
        },
      },
    })

    const approvalSession = reconcileServerHarnessSessions([], discovery(disabled(approval))).sessions[0]
    const questionSession = reconcileServerHarnessSessions([], discovery(disabled(question))).sessions[0]

    expect(approvalSession?.blocks.some((block) => block.role === "approval")).toBe(false)
    expect(questionSession?.pendingQuestion).toBeUndefined()
  })

  it("updates an existing server session when a durable question appears", () => {
    const question = discoveredQuestion()
    const initial = {
      ...question,
      detail: {
        ...question.detail,
        snapshot: { ...question.detail.snapshot, interactions: [] },
      },
    }
    const first = reconcileServerHarnessSessions([], discovery(initial))
    const second = reconcileServerHarnessSessions(first.sessions, discovery(question))

    expect(second.changed).toBe(true)
    expect(second.sessions[0]?.pendingQuestion?.requestId).toBe(serverHarnessPresentationRequestID("hint_question"))
  })

  it("merges a marked GUI bridge record without changing its local tab id", () => {
    const local = {
      ...newSession("codex", "/repo"),
      id: "gui_local",
      serverHarnessProvider: "codex" as const,
      providerSessionId: "harness_1",
      blocks: [{ id: "old", role: "user" as const, text: "old copy" }],
    }

    const result = reconcileServerHarnessSessions([local], discovery(discovered()))

    expect(result.sessions).toHaveLength(1)
    expect(result.sessions[0]).toMatchObject({ id: "gui_local", providerSessionId: "harness_1" })
    expect(result.sessions[0]?.blocks.some((block) => block.text === "old copy")).toBe(false)
  })

  it("leaves an unmarked legacy record alone and adds the canonical server session", () => {
    const legacy = {
      ...newSession("codex", "/repo"),
      id: "legacy_local",
      serverHarnessProvider: undefined,
      providerSessionId: "harness_1",
      blocks: [{ id: "legacy", role: "user" as const, text: "legacy copy" }],
    }

    const result = reconcileServerHarnessSessions([legacy], discovery(discovered()))

    expect(result.sessions).toHaveLength(2)
    expect(result.sessions.find((session) => session.id === "legacy_local")).toBe(legacy)
    expect(result.sessions.find((session) => session.id === "harness_1")).toMatchObject({
      serverHarnessProvider: "codex",
      providerSessionId: "harness_1",
    })
  })

  it("does not duplicate blocks on a repeated unchanged server sync", () => {
    const first = reconcileServerHarnessSessions([], discovery(discovered()))
    const second = reconcileServerHarnessSessions(first.sessions, discovery(discovered()))

    expect(second.changed).toBe(false)
    expect(second.sessions[0]).toBe(first.sessions[0])
    expect(second.sessions[0]?.blocks).toHaveLength(first.sessions[0]?.blocks.length ?? 0)
  })

  it("keeps follower state that arrives while discovery reads an older snapshot", () => {
    const initial = reconcileServerHarnessSessions([], discovery(discovered())).sessions[0]!
    const live = {
      ...initial,
      blocks: [...initial.blocks, { id: "live_output", role: "assistant" as const, text: "Newer output." }],
      busy: false,
      turnReady: false,
    }
    const stale = reconcileServerHarnessSessions([live], discovery(discovered()))
    const result = preserveLiveServerHarnessSessions([live], stale, new Set(["harness_1"]))

    expect(result.sessions).toEqual([live])
    expect(result.sessions[0]).toBe(live)
    expect(result.bound[0]).toBe(live)
    expect(result.changed).toBe(false)
  })

  it("prunes a server binding missing from an authoritative discovery without touching legacy or unbound drafts", () => {
    const remote = reconcileServerHarnessSessions([], discovery(discovered())).sessions[0]
    const legacy = {
      ...newSession("codex", "/repo"),
      id: "legacy_local",
      serverHarnessProvider: undefined,
      providerSessionId: "harness_1",
    }
    const draft = {
      ...newSession("codex", "/repo"),
      id: "local_draft",
      serverHarnessProvider: "codex" as const,
    }

    const result = reconcileServerHarnessSessions([remote, legacy, draft], discovery())

    expect(result.changed).toBe(true)
    expect(result.sessions).toEqual([legacy, draft])
    expect(result.bound).toEqual([])
  })

  it("does not turn an unavailable discovery into an authoritative empty response", async () => {
    const listHarnessSessions = vi.fn(async () => {
      throw new Error("server unavailable")
    })
    const synchronizer = createServerHarnessSynchronizer({ listHarnessSessions })

    await expect(synchronizer.discover()).rejects.toThrow("server unavailable")
  })

  it("coalesces visible refresh ticks until the current server pass settles", async () => {
    const complete: (() => void)[] = []
    const refresh = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          complete.push(resolve)
        }),
    )
    let tick: (() => void) | undefined
    const loop = createServerHarnessRefreshLoop(refresh, {
      isVisible: () => true,
      schedule(next, intervalMs) {
        tick = next
        expect(intervalMs).toBe(SERVER_HARNESS_REFRESH_MS)
        return () => undefined
      },
      subscribeVisibility: () => () => undefined,
    })

    loop.refresh()
    await Promise.resolve()
    tick?.()
    tick?.()
    expect(refresh).toHaveBeenCalledTimes(1)

    complete.shift()?.()
    await new Promise<void>((resolve) => setTimeout(resolve, 0))
    expect(refresh).toHaveBeenCalledTimes(2)

    complete.shift()?.()
    loop.dispose()
  })

  it("does not refresh while hidden and tears down interval and visibility listeners", async () => {
    const stop = vi.fn()
    const unsubscribe = vi.fn()
    const refresh = vi.fn()
    let tick: (() => void) | undefined
    let visible = false
    let onVisible: (() => void) | undefined
    const loop = createServerHarnessRefreshLoop(refresh, {
      isVisible: () => visible,
      schedule(next) {
        tick = next
        return stop
      },
      subscribeVisibility(next) {
        onVisible = next
        return unsubscribe
      },
    })

    loop.refresh()
    tick?.()
    expect(refresh).not.toHaveBeenCalled()

    visible = true
    onVisible?.()
    await Promise.resolve()
    expect(refresh).toHaveBeenCalledTimes(1)

    loop.dispose()
    expect(stop).toHaveBeenCalledOnce()
    expect(unsubscribe).toHaveBeenCalledOnce()
  })
})
