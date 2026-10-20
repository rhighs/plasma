import { describe, expect, it, vi } from "vitest"
import { createSupercodeAdapter, createSupercodeHarnessAdapter, modelRef } from "./supercodeAdapter"
import type {
  SupercodeHarnessDetail,
  SupercodeHarnessLogEntry,
  SupercodeHarnessSnapshot,
  SupercodeTransport,
} from "./supercodeTransport"
import { modelsFromCatalog, refreshSupercodeCatalog } from "./supercodeCatalog"
import { sameSupercodeEndpoint, supercodeAuthorization } from "./supercodeEndpoint"
import { serverHarnessPresentationRequestID } from "./serverHarnessInteraction"
import {
  defaultModelId,
  preferredModelSettings,
  resetHarnessModelOverlays,
  supercodeCatalogError,
} from "../../../../features/sessions/model/models"
import { supercodeLocation } from "./supercodeTransport"
import { loadQuestionDraft, saveQuestionDraft } from "../../../../features/sessions/model/questionDraft"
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
    skills: async () => [],
    settings: async () => ({ modelSource: "unavailable", globalDiffers: false, tiers: [], agents: [] }),
    updateSettings: async () => undefined,
    sessionModel: async () => undefined,
    sessionGoal: async () => undefined,
    switchModel: async () => undefined,
    createSession: async () => ({ id: "sc_1" }),
    deleteSession: vi.fn(async () => undefined),
    forkSession: async () => ({ id: "sc_fork" }),
    nativePreview: async (input) => ({
      source: input.source,
      sourceID: "src-1",
      messages: 2,
      bytes: input.content.length,
      omitted: { tools: 0, attachments: 0 },
      capabilities: { nativeResume: false, contextHandoff: true },
    }),
    nativeImport: async () => ({ session: { id: "sc_imported" } as never, deduped: false }),
    sessionTranscript: async (sessionID) => ({
      session: { id: sessionID, title: "Imported" } as never,
      messages: [],
    }),
    sessionUltracode: async () => false,
    setSessionUltracode: async () => undefined,
    browserStatus: async () => ({ available: false, connected: false, paired: false, stale: false }),
    browserPages: async () => [],
    browserNavigate: async () => ({ tabId: 1, url: "", loaded: true }),
    browserScreenshot: async () => ({ tabId: 1, mime: "image/png" as const, data: "" }),
    workflowDefinitions: async () => [],
    workflowRuns: async () => [],
    recentWorkflowRuns: async () => [],
    workflowDetail: async () => {
      throw new Error("no workflow")
    },
    startWorkflow: async () => {
      throw new Error("no workflow")
    },
    controlWorkflow: async () => {
      throw new Error("no workflow")
    },
    saveWorkflow: async () => {
      throw new Error("no workflow")
    },
    workflowDesigns: async () => [],
    saveWorkflowDesign: async () => {
      throw new Error("no workflow")
    },
    reviseWorkflowDesign: async () => {
      throw new Error("no workflow")
    },
    prompt: vi.fn(async () => undefined),
    interrupt: vi.fn(async () => undefined),
    workerSnapshot: vi.fn(async () => null),
    compact: vi.fn(async () => undefined),
    sessionMetadata: async () => ({}),
    updateMetadata: vi.fn(async () => undefined),
    synthetic: vi.fn(async () => undefined),
    permissions: async () => [],
    reply: vi.fn(async () => undefined),
    forms: async () => [],
    replyForm: vi.fn(async () => undefined),
    cancelForm: vi.fn(async () => undefined),
    follow: async (sessionID, signal, onEvent, onSettled, onReady) => {
      events.set(sessionID, onEvent)
      settle.set(sessionID, onSettled)
      onReady?.()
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

const questionForm = {
  id: "frm_1",
  title: "Questions",
  metadata: { kind: "question" },
  fields: [
    {
      key: "q0",
      type: "string",
      title: "Mode",
      description: "Which mode?",
      custom: true,
      options: [
        { value: "Build", label: "Build" },
        { value: "Plan", label: "Plan" },
      ],
    },
    {
      key: "q1",
      type: "multiselect",
      title: "Parts",
      description: "Which parts?",
      custom: true,
      options: [
        { value: "Api", label: "Api" },
        { value: "Ui", label: "Ui" },
      ],
    },
  ],
}

async function askedTurn(overrides: Partial<SupercodeTransport>) {
  const transport = stubTransport(overrides)
  const adapter = createSupercodeAdapter(transport)
  const events: HarnessEvent[] = []
  const sending = adapter.sendTurn(turn("go", (event) => events.push(event)))
  await vi.waitFor(() => expect(events.find((event) => event.type === "question.asked")).toBeDefined(), {
    timeout: 3000,
  })
  const asked = events.find((event) => event.type === "question.asked")!
  const finish = async () => {
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
  }
  return { adapter, events, asked, finish }
}

describe("supercode questions", () => {
  it("carries the required flag from the form to the question", async () => {
    const form = {
      ...questionForm,
      fields: [{ ...questionForm.fields[0]!, required: true }, questionForm.fields[1]!],
    }
    const { asked, finish } = await askedTurn({ forms: async () => [form] })
    if (asked.type !== "question.asked") throw new Error("expected question")
    expect(asked.questions.map((q) => q.required)).toEqual([true, undefined])
    await finish()
  })

  it("surfaces a batched question form and submits all answers in one reply", async () => {
    const replyForm = vi.fn(async () => undefined)
    const { adapter, events, asked, finish } = await askedTurn({ forms: async () => [questionForm], replyForm })
    if (asked.type !== "question.asked") throw new Error("expected question")
    expect(asked.questions.map((q) => [q.id, q.multiSelect, q.allowCustom])).toEqual([
      ["q0", false, true],
      ["q1", true, true],
    ])
    adapter.respondQuestion?.("thread-1", asked.requestId, {
      kind: "answered",
      answers: { q0: ["Plan"], q1: ["Api", "__custom__"] },
      custom: { q1: "Docs" },
    })
    await vi.waitFor(() => expect(events.some((event) => event.type === "question.resolved")).toBe(true))
    expect(replyForm).toHaveBeenCalledOnce()
    expect(replyForm).toHaveBeenCalledWith({
      sessionID: "sc_1",
      formID: "frm_1",
      answer: { q0: "Plan", q1: ["Api", "Docs"] },
    })
    expect(events.find((event) => event.type === "question.resolved")).toMatchObject({ decision: "answered" })
    await finish()
  })

  it("cancels the form when the user skips", async () => {
    const cancelForm = vi.fn(async () => undefined)
    const replyForm = vi.fn(async () => undefined)
    const { adapter, events, asked, finish } = await askedTurn({
      forms: async () => [questionForm],
      cancelForm,
      replyForm,
    })
    if (asked.type !== "question.asked") throw new Error("expected question")
    adapter.respondQuestion?.("thread-1", asked.requestId, { kind: "skipped" })
    await vi.waitFor(() => expect(events.some((event) => event.type === "question.resolved")).toBe(true))
    expect(cancelForm).toHaveBeenCalledWith({ sessionID: "sc_1", formID: "frm_1" })
    expect(replyForm).not.toHaveBeenCalled()
    expect(events.find((event) => event.type === "question.resolved")).toMatchObject({ decision: "skipped" })
    await finish()
  })

  it("keeps the question open when the server rejects the answer", async () => {
    const replyForm = vi.fn(async () => {
      throw new Error("Form already settled")
    })
    const { adapter, events, asked, finish } = await askedTurn({ forms: async () => [questionForm], replyForm })
    if (asked.type !== "question.asked") throw new Error("expected question")
    adapter.respondQuestion?.("thread-1", asked.requestId, { kind: "answered", answers: { q0: ["Build"] } })
    await vi.waitFor(() => expect(events.some((event) => event.type === "status")).toBe(true))
    expect(events.some((event) => event.type === "question.resolved")).toBe(false)
    adapter.respondQuestion?.("thread-1", asked.requestId, { kind: "answered", answers: { q0: ["Build"] } })
    expect(replyForm).toHaveBeenCalledTimes(2)
    await finish()
  })

  it("keys the draft to the form and expires a form that vanished past its deadline", async () => {
    let pending = [{ ...questionForm, metadata: { kind: "question", expiresAt: Date.now() - 1 } }]
    const { events, asked, finish } = await askedTurn({ forms: async () => pending })
    if (asked.type !== "question.asked") throw new Error("expected question")
    expect(asked.draftKey).toBe("form:frm_1")
    expect(asked.expiresAt).toBeTypeOf("number")
    saveQuestionDraft(asked.draftKey, { step: 1, answers: { q0: ["Plan"] }, custom: {} })
    pending = []
    await vi.waitFor(
      () => expect(events.find((event) => event.type === "question.resolved")).toMatchObject({ decision: "expired" }),
      { timeout: 3000 },
    )
    expect(loadQuestionDraft("form:frm_1")).toBeUndefined()
    await finish()
  })

  it("passes the submitted reply with the resolution and clears the draft", async () => {
    const { adapter, events, asked, finish } = await askedTurn({ forms: async () => [questionForm] })
    if (asked.type !== "question.asked") throw new Error("expected question")
    saveQuestionDraft(asked.draftKey, { step: 0, answers: { q0: ["Plan"] }, custom: {} })
    adapter.respondQuestion?.("thread-1", asked.requestId, { kind: "answered", answers: { q0: ["Plan"] } })
    await vi.waitFor(() => expect(events.some((event) => event.type === "question.resolved")).toBe(true))
    expect(events.find((event) => event.type === "question.resolved")).toMatchObject({
      decision: "answered",
      reply: { kind: "answered", answers: { q0: ["Plan"] } },
    })
    expect(loadQuestionDraft("form:frm_1")).toBeUndefined()
    await finish()
  })

  it("resolves a question another client settled and ignores non-question forms", async () => {
    let pending = [questionForm, { ...questionForm, id: "frm_2", metadata: { kind: "auth" } }]
    const { events, finish } = await askedTurn({ forms: async () => pending })
    expect(events.filter((event) => event.type === "question.asked")).toHaveLength(1)
    pending = []
    await vi.waitFor(
      () => expect(events.find((event) => event.type === "question.resolved")).toMatchObject({ decision: "cancelled" }),
      {
        timeout: 3000,
      },
    )
    await finish()
  })
})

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
    expect(prompt).toHaveBeenCalledWith({
      sessionID: "sc_1",
      text: "hello",
      id: expect.stringMatching(/^msg_/),
      skills: undefined,
    })
    expect(onAccepted).toHaveBeenCalledOnce()
    // The turn is still pending: the server owns execution until it settles.
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
  })

  it("forks a bound session before a message on the server and leaves the original bound", async () => {
    const forkSession = vi.fn(async () => ({ id: "sc_branch" }))
    const prompt = vi.fn(async () => undefined)
    const adapter = createSupercodeAdapter(stubTransport({ forkSession, prompt }))
    adapter.bindSession("thread-1", "sc_orig", "/repo")
    const id = await adapter.forkSession!("thread-1", "msg_3")
    expect(id).toBe("sc_branch")
    expect(forkSession).toHaveBeenCalledWith({ sessionID: "sc_orig", before: "msg_3" })
    adapter.bindSession("thread-2", id, "/repo")
    await adapter.steerTurn({ sessionId: "thread-2", text: "edited" } as never)
    expect(prompt).toHaveBeenCalledWith(expect.objectContaining({ sessionID: "sc_branch", text: "edited" }))
    await adapter.steerTurn({ sessionId: "thread-1", text: "orig" } as never)
    expect(prompt).toHaveBeenLastCalledWith(expect.objectContaining({ sessionID: "sc_orig" }))
  })

  it("reports the admitted message id so a later fork can branch before that message", async () => {
    const prompt = vi.fn(async () => undefined)
    const forkSession = vi.fn(async () => ({ id: "sc_branch" }))
    const transport = stubTransport({ prompt, forkSession })
    const adapter = createSupercodeAdapter(transport)
    const events: HarnessEvent[] = []
    const sending = adapter.sendTurn(turn("go", (event) => events.push(event)))
    await vi.waitFor(() => expect(events.find((event) => event.type === "turn.started")).toBeDefined())
    const started = events.find((event) => event.type === "turn.started")!
    const sent = prompt.mock.calls[0]![0] as { id: string }
    expect(started).toEqual({ type: "turn.started", providerTurnId: sent.id })
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
    await adapter.forkSession!("thread-1", sent.id)
    expect(forkSession).toHaveBeenCalledWith({ sessionID: "sc_1", before: sent.id })
  })

  it("imports native history through the server and reports dedupe and unavailability", async () => {
    const nativeImport = vi.fn(async () => ({ session: { id: "sc_imported" } as never, deduped: true }))
    const adapter = createSupercodeAdapter(stubTransport({ nativeImport }))
    const res = await adapter.nativeHistory!.import("claude", "{}", "/repo")
    expect(nativeImport).toHaveBeenCalledWith({ source: "claude", content: "{}", directory: "/repo" })
    expect(res.deduped).toBe(true)
    expect(res.session.id).toBe("sc_imported")
    const down = createSupercodeAdapter(stubTransport({ connect: async () => "unavailable", nativeImport }))
    await expect(down.nativeHistory!.preview("codex", "{}")).rejects.toThrow("No Supercode server is connected")
    nativeImport.mockClear()
    await expect(down.nativeHistory!.import("codex", "{}", "/repo")).rejects.toThrow("No Supercode server is connected")
    expect(nativeImport).not.toHaveBeenCalled()
  })

  it("rejects forking an unbound session and surfaces server rejection", async () => {
    const forkSession = vi.fn(async () => {
      throw new Error("message not found")
    })
    const adapter = createSupercodeAdapter(stubTransport({ forkSession }))
    await expect(adapter.forkSession!("none", "msg_1")).rejects.toThrow("No Supercode session is bound")
    adapter.bindSession("t", "sc_orig", "/repo")
    await expect(adapter.forkSession!("t", "stale")).rejects.toThrow("message not found")
  })

  it("does not fork while the server is unavailable", async () => {
    const forkSession = vi.fn(async () => ({ id: "x" }))
    const adapter = createSupercodeAdapter(stubTransport({ connect: async () => "unavailable", forkSession }))
    adapter.bindSession("t", "sc_orig", "/repo")
    await expect(adapter.forkSession!("t", "m")).rejects.toThrow("No Supercode server is connected")
    expect(forkSession).not.toHaveBeenCalled()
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
    expect(prompt).toHaveBeenCalledWith({
      sessionID: "sc_existing",
      text: "again",
      id: expect.stringMatching(/^msg_/),
      skills: undefined,
    })
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_existing")
    await sending
  })

  it("lists location-scoped server skills and sends IDs as typed attachments", async () => {
    const skills = vi.fn(async () => [
      { id: "server-only", name: "review", description: "Review", path: "/remote/review" },
    ])
    const prompt = vi.fn(async () => undefined)
    const transport = stubTransport({ skills, prompt })
    const adapter = createSupercodeAdapter(transport)
    expect(await adapter.listSkills?.("/remote")).toEqual([
      { id: "server-only", name: "review", description: "Review", path: "/remote/review" },
    ])
    expect(skills).toHaveBeenCalledWith("/remote")
    adapter.bindSession("thread-1", "sc_existing", "/remote")
    const sending = adapter.sendTurn({
      ...turn("/review inspect", () => undefined),
      cwd: "/remote",
      skillIDs: ["server-only"],
    })
    await vi.waitFor(() =>
      expect(prompt).toHaveBeenCalledWith({
        sessionID: "sc_existing",
        text: "/review inspect",
        id: expect.stringMatching(/^msg_/),
        skills: ["server-only"],
      }),
    )
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_existing")
    await sending
    await adapter.steerTurn({
      sessionId: "thread-1",
      cwd: "/remote",
      model: "supercode:default",
      text: "/review next",
      skillIDs: ["server-only"],
    })
    expect(prompt).toHaveBeenLastCalledWith({
      sessionID: "sc_existing",
      id: expect.stringMatching(/^msg_/),
      text: "/review next",
      skills: ["server-only"],
    })
  })

  it("creates new sessions with exact custom provider, model, and variant", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_variant" }))
    const transport = stubTransport({ createSession })
    const sending = createSupercodeAdapter(transport).sendTurn({
      ...turn("variant", () => undefined),
      model: "supercode:custom/chat",
      modelSettings: { variant: "deep" },
    })
    await vi.waitFor(() =>
      expect(createSession).toHaveBeenCalledWith({
        title: "variant",
        directory: "/repo",
        model: { providerID: "custom", id: "chat", variant: "deep" },
      }),
    )
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_variant")
    await sending
  })

  it("switches an existing server session and checks the confirmed model", async () => {
    const switchModel = vi.fn(async () => undefined)
    const adapter = createSupercodeAdapter(
      stubTransport({ switchModel, sessionModel: async () => ({ providerID: "custom", id: "chat", variant: "deep" }) }),
    )
    adapter.bindSession("thread-1", "sc_existing", "/repo")
    expect(await adapter.readModel?.("thread-1")).toEqual({ providerID: "custom", id: "chat", variant: "deep" })
    await adapter.switchModel?.("thread-1", "supercode:custom/chat", { variant: "deep" })
    expect(switchModel).toHaveBeenCalledWith({
      sessionID: "sc_existing",
      model: { providerID: "custom", id: "chat", variant: "deep" },
    })
  })

  it("rejects a model switch the server did not confirm, without silently changing the draft", async () => {
    const adapter = createSupercodeAdapter(
      stubTransport({
        sessionModel: async () => ({ providerID: "custom", id: "old" }),
      }),
    )
    adapter.bindSession("thread-1", "sc_existing", "/repo")
    await expect(adapter.switchModel?.("thread-1", "supercode:custom/new", {})).rejects.toThrow("did not confirm")
    expect(modelRef("supercode:custom/new", { variant: "deep" })).toEqual({
      providerID: "custom",
      id: "new",
      variant: "deep",
    })
  })

  it("refuses to fabricate work when no server is connected", async () => {
    const adapter = createSupercodeAdapter(
      stubTransport({ connect: async () => "unavailable", prompt: vi.fn(async () => undefined) }),
    )
    await expect(adapter.sendTurn(turn("hello", () => undefined))).rejects.toThrow("No Supercode server is connected")
  })

  it("does not admit a prompt when the live log cannot establish its replay boundary", async () => {
    const prompt = vi.fn(async () => undefined)
    const adapter = createSupercodeAdapter(
      stubTransport({
        prompt,
        follow: async () => {
          throw new Error("Log unavailable")
        },
      }),
    )
    adapter.bindSession("thread-1", "sc_existing", "/repo")
    await expect(adapter.sendTurn(turn("next", () => undefined))).rejects.toThrow("Log unavailable")
    expect(prompt).not.toHaveBeenCalled()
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

  it("does not replay transcript blocks hydrated from the server snapshot", async () => {
    const runHarness = vi.fn(async (input: { sessionID: string; text: string; id?: string }) => ({
      id: input.id ?? "hrun_missing",
      launchID: "hlaunch_1",
      text: input.text,
      dispatch: "admitted" as const,
    }))
    const snapshot: SupercodeHarnessSnapshot = {
      ...HARNESS_DETAIL.snapshot,
      transcript: [{ runID: "hrun_restored", ordinal: 0, kind: "output", text: "already rendered" }],
    }
    const adapter = createSupercodeAdapter(
      stubTransport({
        runHarness,
        followHarness: async ({ signal, onSnapshot }) => {
          onSnapshot?.(snapshot)
          await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }))
        },
      }),
      { harnessProvider: "codex" },
    )
    const received: HarnessEvent[] = []
    adapter.bindSession("thread-1", "harness_1", "/repo", [
      { id: "harness_hrun_restored_0", role: "assistant", text: "already rendered" },
    ])
    const sending = adapter.sendTurn(turn("next", (event) => received.push(event)))

    try {
      await vi.waitFor(() => expect(runHarness).toHaveBeenCalledOnce())
      expect(received).not.toContainEqual({ type: "message.delta", text: "already rendered" })
    } finally {
      await adapter.stopSession("thread-1")
      await sending
    }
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

vi.mock("../../../../platform/tauri/fs", async (orig) => ({
  ...(await orig<Record<string, unknown>>()),
  gitStagedContext: vi.fn(async () => ({ branch: "main", summary: "a.ts | 1 +", patch: "+x" })),
}))

describe("supercode adapter text generation", () => {
  it("generates a commit message through a server session, not a native CLI", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_msg" }))
    const prompt = vi.fn(async (_input: { sessionID: string; text: string }) => undefined)
    const transport = stubTransport({ createSession, prompt })
    const adapter = createSupercodeAdapter(transport)
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit
    const settle = (transport as unknown as { settle(sessionID: string): void }).settle

    const running = adapter.generateCommitMessage?.("/repo")
    await vi.waitFor(() => expect(prompt).toHaveBeenCalled())
    expect(prompt.mock.calls[0]?.[0].sessionID).toBe("sc_msg")
    expect(prompt.mock.calls[0]?.[0].text).toContain("+x")

    emit("sc_msg", { type: "message.delta", text: '{"subject":"fix(core): handle empty diff","body":"why"}' })
    settle("sc_msg")
    await expect(running).resolves.toBe("fix(core): handle empty diff\n\nwhy")
  })

  it("rejects when the server is not connected", async () => {
    const adapter = createSupercodeAdapter(stubTransport({ connect: async () => "unavailable" }))
    await expect(adapter.generateCommitMessage?.("/repo")).rejects.toThrow(/No Supercode server/)
  })

  it("returns no branch name when generation fails", async () => {
    const adapter = createSupercodeAdapter(stubTransport({ connect: async () => "unavailable" }))
    await expect(adapter.generateBranchName?.("/repo", "add a thing")).resolves.toBeNull()
  })
})

describe("supercode adapter reconnect", () => {
  it("retries a failed prompt with the same id and reports unknown delivery if it keeps failing", async () => {
    const ids: (string | undefined)[] = []
    const prompt = vi.fn(async (input: { id?: string }) => {
      ids.push(input.id)
      throw new Error("socket closed")
    })
    const transport = stubTransport({ prompt })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread-1", "sc_1", "/repo")
    await expect(adapter.sendTurn(turn("hello", () => undefined))).rejects.toThrow(/delivery is unknown/)
    expect(ids).toHaveLength(2)
    expect(ids[0]).toMatch(/^msg_/)
    expect(ids[1]).toBe(ids[0])
  })

  it("accepts the turn when the retry of an uncertain prompt succeeds", async () => {
    let calls = 0
    const prompt = vi.fn(async () => {
      calls += 1
      if (calls === 1) throw new Error("socket closed")
    })
    const transport = stubTransport({ prompt })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread-1", "sc_1", "/repo")
    const onAccepted = vi.fn()
    const sending = adapter.sendTurn({ ...turn("hello", () => undefined), onAccepted })
    await vi.waitFor(() => expect(onAccepted).toHaveBeenCalledOnce())
    ;(transport as unknown as { settle(sessionID: string): void }).settle("sc_1")
    await sending
    expect(prompt).toHaveBeenCalledTimes(2)
  })

  it("surfaces connection states and a lost log as events instead of swallowing them", async () => {
    const events: HarnessEvent[] = []
    const transport = stubTransport({
      follow: async (_id, _signal, _onEvent, _onSettled, onReady, onState) => {
        onReady?.()
        onState?.("reconnecting")
        onState?.("offline")
        throw new Error("The Supercode server is unreachable")
      },
    })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread-1", "sc_1", "/repo")
    await adapter.sendTurn(turn("hello", (event) => events.push(event)))
    expect(events).toContainEqual({ type: "status", key: "connection", text: "Reconnecting" })
    expect(events).toContainEqual({ type: "status", key: "connection", text: "Offline" })
    expect(events).toContainEqual({ type: "session.error", message: "The Supercode server is unreachable" })
  })

  it("detaching the GUI does not interrupt the server session", async () => {
    const interrupt = vi.fn(async () => undefined)
    const transport = stubTransport({ interrupt })
    const adapter = createSupercodeAdapter(transport)
    adapter.bindSession("thread-1", "sc_1", "/repo")
    const sending = adapter.sendTurn(turn("hello", () => undefined))
    await vi.waitFor(() => expect(transport.prompt).toHaveBeenCalled())
    await adapter.stopSession("thread-1")
    await sending
    expect(interrupt).not.toHaveBeenCalled()
  })
})

describe("supercode catalog", () => {
  it("maps the server's providers and models into the UI catalog", () => {
    const models = modelsFromCatalog({
      providers: [{ id: "anthropic", name: "Anthropic", models: ["sonnet"] }],
      models: [{ id: "sonnet", name: "Sonnet", providerID: "anthropic", variants: [], contextWindow: 200_000 }],
    })
    expect(models).toEqual([
      {
        id: "supercode:anthropic/sonnet",
        harness: "supercode",
        name: "Sonnet",
        nativeId: "sonnet",
        provider: { id: "anthropic", name: "Anthropic" },
        settings: undefined,
        contextWindow: 200_000,
      },
    ])
  })

  it("uses the server default rather than the first catalog entry and exposes variants", async () => {
    const transport = stubTransport({
      catalog: async () => ({
        providers: [{ id: "custom", name: "Custom", models: ["alpha", "omega"] }],
        models: [
          { id: "alpha", name: "Alpha", providerID: "custom", variants: [] },
          { id: "omega", name: "Omega", providerID: "custom", variants: ["deep"] },
        ],
        defaultModel: { providerID: "custom", id: "omega", variant: "deep" },
      }),
    })
    await refreshSupercodeCatalog(transport, "/repo")
    expect(defaultModelId("supercode")).toBe("supercode:custom/omega")
    expect(modelsFromCatalog(await transport.catalog("/repo"))[1].settings?.[0]?.options).toEqual([
      { value: "", label: "Default" },
      { value: "deep", label: "deep" },
    ])
    expect(preferredModelSettings(modelsFromCatalog(await transport.catalog("/repo"))[1])).toEqual({ variant: "deep" })
    resetHarnessModelOverlays()
  })

  it("reports catalog refresh errors without replacing an already selected server model", async () => {
    await refreshSupercodeCatalog(
      stubTransport({
        catalog: async () => ({
          providers: [{ id: "custom", name: "Custom", models: ["chat"] }],
          models: [{ id: "chat", name: "Chat", providerID: "custom", variants: [] }],
          defaultModel: { providerID: "custom", id: "chat" },
        }),
      }),
      "/repo",
    )
    await expect(
      refreshSupercodeCatalog(
        stubTransport({
          catalog: async () => {
            throw new Error("Catalog offline")
          },
        }),
        "/repo",
      ),
    ).rejects.toThrow("Catalog offline")
    expect(defaultModelId("supercode")).toBe("supercode:custom/chat")
    expect(supercodeCatalogError()).toBe("Catalog offline")
    resetHarnessModelOverlays()
  })

  it("selects the same location for catalog, skills, MCP and settings consumers", () => {
    expect(supercodeLocation("/repo/project")).toEqual({ location: { directory: "/repo/project" } })
    expect(supercodeLocation()).toEqual({})
  })
})

describe("supercode compaction", () => {
  it("compacts the bound server session through the server, never as chat text", async () => {
    const compact = vi.fn(async () => undefined)
    const prompt = vi.fn(async () => undefined)
    const adapter = createSupercodeAdapter(stubTransport({ compact, prompt }))
    adapter.bindSession("thread-1", "sc_9", "/repo")
    await adapter.compactContext?.({ sessionId: "thread-1", cwd: "/repo", model: "supercode:default" })
    expect(compact).toHaveBeenCalledWith("sc_9")
    expect(prompt).not.toHaveBeenCalled()
  })

  it("rejects when no server session is bound and surfaces server rejection", async () => {
    const compact = vi.fn(async () => {
      throw new Error("session busy")
    })
    const adapter = createSupercodeAdapter(stubTransport({ compact }))
    await expect(
      adapter.compactContext?.({ sessionId: "thread-2", cwd: "/repo", model: "supercode:default" }),
    ).rejects.toThrow("No Supercode session is bound")
    expect(compact).not.toHaveBeenCalled()
    adapter.bindSession("thread-2", "sc_2", "/repo")
    await expect(
      adapter.compactContext?.({ sessionId: "thread-2", cwd: "/repo", model: "supercode:default" }),
    ).rejects.toThrow("session busy")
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
