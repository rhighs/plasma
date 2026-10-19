import { describe, expect, it, vi } from "vitest"
import { createSupercodeAdapter, modelRef } from "./supercodeAdapter"
import type { SupercodeTransport } from "./supercodeTransport"
import { modelsFromCatalog, refreshSupercodeCatalog } from "./supercodeCatalog"
import {
  defaultModelId,
  preferredModelSettings,
  resetHarnessModelOverlays,
  supercodeCatalogError,
} from "../../../../features/sessions/model/models"
import { supercodeLocation } from "./supercodeTransport"
import { sameSupercodeEndpoint, supercodeAuthorization } from "./supercodeEndpoint"
import type { HarnessEvent } from "../../core/types"

/** A stub transport: the adapter is exercised without a live server. */
function stubTransport(overrides: Partial<SupercodeTransport> = {}): SupercodeTransport {
  const events = new Map<string, (event: HarnessEvent) => void>()
  const settle = new Map<string, (() => void) | undefined>()
  const base: SupercodeTransport = {
    status: () => "connected",
    connect: async () => "connected",
    disconnect: async () => undefined,
    catalog: async () => ({ providers: [], models: [] }),
    skills: async () => [],
    settings: async () => ({ modelSource: "unavailable", globalDiffers: false, tiers: [], agents: [] }),
    updateSettings: async () => undefined,
    sessionModel: async () => undefined,
    switchModel: async () => undefined,
    createSession: async () => ({ id: "sc_1" }),
    prompt: vi.fn(async () => undefined),
    interrupt: vi.fn(async () => undefined),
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
  }
  const transport = { ...base, ...overrides }
  return Object.assign(transport, {
    emit: (sessionID: string, event: HarnessEvent) => events.get(sessionID)?.(event),
    settle: (sessionID: string) => settle.get(sessionID)?.(),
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
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_1", text: "hello", id: undefined, skills: undefined })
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
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_existing", text: "again", id: undefined, skills: undefined })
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
        id: undefined,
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
    expect(prompt).toHaveBeenLastCalledWith({ sessionID: "sc_existing", text: "/review next", skills: ["server-only"] })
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
