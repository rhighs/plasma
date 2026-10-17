import { describe, expect, it, vi } from "vitest";
import { createSupercodeAdapter } from "./supercodeAdapter";
import type { SupercodeTransport } from "./supercodeTransport";
import { modelsFromCatalog } from "./supercodeCatalog";
import { sameSupercodeEndpoint, supercodeAuthorization } from "./supercodeEndpoint";
import type { HarnessEvent } from "../../core/types";

/** A stub transport: the adapter is exercised without a live server. */
function stubTransport(overrides: Partial<SupercodeTransport> = {}): SupercodeTransport {
  const events = new Map<string, (event: HarnessEvent) => void>();
  const settle = new Map<string, (() => void) | undefined>();
  const base: SupercodeTransport = {
    status: () => "connected",
    connect: async () => "connected",
    disconnect: async () => undefined,
    catalog: async () => ({ providers: [], models: [] }),
    createSession: async () => ({ id: "sc_1" }),
    prompt: vi.fn(async () => undefined),
    interrupt: vi.fn(async () => undefined),
    permissions: async () => [],
    reply: vi.fn(async () => undefined),
    follow: async (sessionID, signal, onEvent, onSettled) => {
      events.set(sessionID, onEvent);
      settle.set(sessionID, onSettled);
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }));
    },
  };
  const transport = { ...base, ...overrides };
  return Object.assign(transport, {
    emit: (sessionID: string, event: HarnessEvent) => events.get(sessionID)?.(event),
    settle: (sessionID: string) => settle.get(sessionID)?.(),
  });
}

function turn(text: string, onEvent: (event: HarnessEvent) => void) {
  return {
    sessionId: "thread-1",
    cwd: "/repo",
    model: "supercode:default",
    runtimeMode: "supervised" as const,
    text,
    onEvent,
  };
}

describe("supercode adapter", () => {
  it("creates a server session on the first turn and prompts it", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_1" }));
    const prompt = vi.fn(async () => undefined);
    const transport = stubTransport({ createSession, prompt });
    const adapter = createSupercodeAdapter(transport);
    const onAccepted = vi.fn();
    const sending = adapter.sendTurn({ ...turn("hello", () => undefined), onAccepted });

    await vi.waitFor(() => expect(prompt).toHaveBeenCalled());
    expect(createSession).toHaveBeenCalledWith({
      title: "hello",
      directory: "/repo",
      model: undefined,
    });
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_1", text: "hello", id: undefined });
    expect(onAccepted).toHaveBeenCalledOnce();
    // The turn is still pending: the server owns execution until it settles.
    (transport as unknown as { settle(sessionID: string): void }).settle("sc_1");
    await sending;
  });

  it("reuses the bound session instead of creating another", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_1" }));
    const prompt = vi.fn(async () => undefined);
    const transport = stubTransport({ createSession, prompt });
    const adapter = createSupercodeAdapter(transport);
    adapter.bindSession("thread-1", "sc_existing", "/repo");
    const sending = adapter.sendTurn(turn("again", () => undefined));
    await vi.waitFor(() => expect(prompt).toHaveBeenCalled());

    expect(createSession).not.toHaveBeenCalled();
    expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_existing", text: "again", id: undefined });
    (transport as unknown as { settle(sessionID: string): void }).settle("sc_existing");
    await sending;
  });

  it("refuses to fabricate work when no server is connected", async () => {
    const adapter = createSupercodeAdapter(
      stubTransport({ connect: async () => "unavailable", prompt: vi.fn(async () => undefined) }),
    );
    await expect(adapter.sendTurn(turn("hello", () => undefined))).rejects.toThrow(
      "No Supercode server is connected",
    );
  });

  it("maps approvals onto server replay decisions and stops through interrupt", async () => {
    const reply = vi.fn(async () => undefined);
    const interrupt = vi.fn(async () => undefined);
    const adapter = createSupercodeAdapter(stubTransport({ reply, interrupt }));

    adapter.bindSession("thread-1", "sc_1", "/repo");
    adapter.respondApproval("thread-1", 7, "allow");
    adapter.respondApproval("thread-1", 8, "deny");
    await adapter.cancelTurn("thread-1");

    expect(reply).toHaveBeenNthCalledWith(1, { sessionID: "sc_1", requestID: "7", decision: "once" });
    expect(reply).toHaveBeenNthCalledWith(2, { sessionID: "sc_1", requestID: "8", decision: "reject" });
    expect(interrupt).toHaveBeenCalledWith("sc_1");
  });

  it("forwards followed server activity to the caller", async () => {
    const transport = stubTransport();
    const adapter = createSupercodeAdapter(transport);
    const received: HarnessEvent[] = [];
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit;

    const sending = adapter.sendTurn(turn("hello", (event) => received.push(event)));
    await vi.waitFor(() => expect(received.length).toBeGreaterThan(0));
    emit("sc_1", { type: "message.delta", text: "hi" });
    expect(received).toContainEqual({ type: "message.delta", text: "hi" });
    // providerBound is emitted first so the GUI can persist the server session id.
    expect(received[0]).toEqual({ type: "session.providerBound", providerSessionId: "sc_1" });

    (transport as unknown as { settle(sessionID: string): void }).settle("sc_1");
    await sending;
  });

  it("runs a side question in a fresh server session and returns its text", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_btw" }));
    const prompt = vi.fn(async () => undefined);
    const transport = stubTransport({ createSession, prompt });
    const adapter = createSupercodeAdapter(transport);
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit;
    const settle = (transport as unknown as { settle(sessionID: string): void }).settle;

    const run = adapter.runTextPrompt;
    if (!run) throw new Error("runTextPrompt is not implemented");
    const onThreadId = vi.fn();
    const running = run({ cwd: "/repo", prompt: "why is the sky blue?", onThreadId });

    await vi.waitFor(() => expect(prompt).toHaveBeenCalled());
    expect(createSession).toHaveBeenCalledWith({
      title: "why is the sky blue?",
      directory: "/repo",
      model: undefined,
    });
    expect(onThreadId).toHaveBeenCalledWith("sc_btw");

    emit("sc_btw", { type: "message.delta", text: "Because of " });
    emit("sc_btw", { type: "message.delta", text: "Rayleigh scattering." });
    settle("sc_btw");

    await expect(running).resolves.toBe("Because of Rayleigh scattering.");
  });

  it("continues an existing side-question thread instead of creating a session", async () => {
    const createSession = vi.fn(async () => ({ id: "sc_new" }));
    const prompt = vi.fn(async () => undefined);
    const transport = stubTransport({ createSession, prompt });
    const adapter = createSupercodeAdapter(transport);
    const emit = (transport as unknown as { emit(sessionID: string, event: HarnessEvent): void }).emit;
    const settle = (transport as unknown as { settle(sessionID: string): void }).settle;

    const run = adapter.runTextPrompt;
    if (!run) throw new Error("runTextPrompt is not implemented");
    const running = run({ cwd: "/repo", prompt: "and again?", threadId: "sc_btw" });

    await vi.waitFor(() =>
      expect(prompt).toHaveBeenCalledWith({ sessionID: "sc_btw", text: "and again?" }),
    );
    expect(createSession).not.toHaveBeenCalled();

    emit("sc_btw", { type: "message.delta", text: "ok" });
    settle("sc_btw");
    await expect(running).resolves.toBe("ok");
  });
});

describe("supercode catalog", () => {
  it("maps the server's providers and models into the UI catalog", () => {
    const models = modelsFromCatalog({
      providers: [{ id: "anthropic", name: "Anthropic", models: ["sonnet"] }],
      models: [{ id: "sonnet", name: "Sonnet", providerID: "anthropic" }],
    });
    expect(models).toEqual([
      {
        id: "supercode:anthropic/sonnet",
        harness: "supercode",
        name: "Sonnet",
        nativeId: "sonnet",
        provider: { id: "anthropic", name: "Anthropic" },
      },
    ]);
  });
});

describe("supercode endpoint", () => {
  it("reads an explicit URL and password first", async () => {
    const { resolveSupercodeEndpoint } = await import("./supercodeEndpoint");
    const state = await resolveSupercodeEndpoint({
      getItem: (key) =>
        key === "supercode.supercodeServerUrl" ? "http://127.0.0.1:1234" : "secret",
    });
    expect(state.source).toBe("explicit");
    expect(state.endpoint).toEqual({ url: "http://127.0.0.1:1234", password: "secret" });
  });

  it("reports the absent-server state instead of inventing an endpoint", async () => {
    const { resolveSupercodeEndpoint } = await import("./supercodeEndpoint");
    const state = await resolveSupercodeEndpoint({ getItem: () => null });
    expect(state).toEqual({ endpoint: null, source: "none" });
  });

  it("builds HTTP Basic headers for the server's fixed username", () => {
    expect(supercodeAuthorization({ url: "http://127.0.0.1:1", password: "p" })).toEqual({
      authorization: `Basic ${btoa("supercode:p")}`,
    });
    expect(sameSupercodeEndpoint(null, null)).toBe(true);
    expect(sameSupercodeEndpoint({ url: "a", password: "p" }, { url: "b", password: "p" })).toBe(false);
  });
});
