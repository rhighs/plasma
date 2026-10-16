import { Supercode } from "@supercode/client";
import type { HarnessEvent } from "../../core/types";
import {
  resolveSupercodeEndpoint,
  sameSupercodeEndpoint,
  supercodeAuthorization,
  type SupercodeEndpoint,
} from "./supercodeEndpoint";

export type SupercodeConnectionStatus = "disconnected" | "connecting" | "connected" | "unavailable";

export type SupercodeCatalog = {
  providers: { id: string; name: string; models: string[] }[];
  models: { id: string; name: string; providerID: string }[];
};

export type SupercodePermission = {
  id: string;
  sessionID: string;
  action: string;
  resources: string[];
  message?: string;
};

/**
 * The transport is deliberately injectable: the desktop client talks to the
 * server over HTTP, and tests drive the same adapter against a stub instead of
 * mocking a live server (AGENTS.md: no globalThis mocks).
 */
export type SupercodeTransport = {
  status(): SupercodeConnectionStatus;
  /** Resolves the current endpoint, connecting when one is available. */
  connect(): Promise<SupercodeConnectionStatus>;
  disconnect(): Promise<void>;
  catalog(): Promise<SupercodeCatalog>;
  createSession(input: {
    title?: string;
    directory: string;
    model?: { id: string; providerID: string };
  }): Promise<{ id: string }>;
  prompt(input: { sessionID: string; text: string; id?: string }): Promise<void>;
  interrupt(sessionID: string): Promise<void>;
  permissions(sessionID: string): Promise<SupercodePermission[]>;
  reply(input: { sessionID: string; requestID: string; decision: "once" | "always" | "reject" }): Promise<void>;
  /** Durable, replayable activity for one session. `onSettled` fires when a turn ends. */
  follow(
    sessionID: string,
    signal: AbortSignal,
    onEvent: (event: HarnessEvent) => void,
    onSettled?: () => void,
  ): Promise<void>;
};

export function createSupercodeTransport(options?: {
  resolveEndpoint?: () => Promise<SupercodeEndpoint | null>;
  headers?: (endpoint: SupercodeEndpoint) => Record<string, string>;
}): SupercodeTransport {
  let endpoint: SupercodeEndpoint | null = null;
  let client: ReturnType<typeof Supercode.make> | null = null;
  let status: SupercodeConnectionStatus = "disconnected";
  const followers = new Set<AbortController>();

  const ensureClient = async () => {
    const resolved =
      options?.resolveEndpoint !== undefined
        ? await options.resolveEndpoint()
        : (await resolveSupercodeEndpoint()).endpoint;
    if (!resolved) {
      status = "unavailable";
      client = null;
      endpoint = null;
      return null;
    }
    if (client && sameSupercodeEndpoint(endpoint, resolved)) return client;
    endpoint = resolved;
    client = Supercode.make({
      baseUrl: resolved.url,
      headers: (options?.headers ?? supercodeAuthorization)(resolved),
    });
    return client;
  };

  return {
    status: () => status,
    async connect() {
      status = "connecting";
      try {
        const ensured = await ensureClient();
        if (!ensured) return status;
        await ensured.server.info();
        status = "connected";
        return status;
      } catch {
        status = "unavailable";
        return status;
      }
    },
    async disconnect() {
      for (const follower of followers) follower.abort();
      followers.clear();
      client = null;
      endpoint = null;
      status = "disconnected";
    },
    async catalog() {
      const ensured = await ensureClient();
      if (!ensured) throw new Error("No Supercode server is connected");
      const [providers, models] = await Promise.all([ensured.provider.list(), ensured.model.list()]);
      const modelList = models.data ?? [];
      return {
        providers: (providers.data ?? []).map((provider) => ({
          id: provider.id,
          name: provider.name ?? provider.id,
          models: modelList.filter((model) => model.providerID === provider.id).map((model) => model.modelID),
        })),
        models: modelList.map((model) => ({
          id: model.modelID,
          name: model.name ?? model.modelID,
          providerID: model.providerID,
        })),
      };
    },
    async createSession(input) {
      const ensured = await ensureClient();
      if (!ensured) throw new Error("No Supercode server is connected");
      const session = await ensured.session.create({
        title: input.title,
        location: { directory: input.directory },
        model: input.model ?? null,
      });
      return { id: session.id };
    },
    async prompt(input) {
      const ensured = await ensureClient();
      if (!ensured) throw new Error("No Supercode server is connected");
      // The generated input is flat: the prompt body fields are hoisted beside
      // `sessionID`, and the model belongs to the session, not the prompt.
      await ensured.session.prompt({ sessionID: input.sessionID, id: input.id ?? null, text: input.text });
    },
    async interrupt(sessionID) {
      const ensured = await ensureClient();
      if (!ensured) return;
      await ensured.session.interrupt({ sessionID });
    },
    async permissions(sessionID) {
      const ensured = await ensureClient();
      if (!ensured) return [];
      const response = await ensured.permission.request.list({});
      return (response.data ?? [])
        .filter((request) => request.sessionID === sessionID)
        .map((request) => ({
          id: request.id,
          sessionID: request.sessionID,
          action: request.action,
          resources: [...(request.resources ?? [])],
          message: request.message,
        }));
    },
    async reply(input) {
      const ensured = await ensureClient();
      if (!ensured) return;
      await ensured.permission.reply({
        sessionID: input.sessionID,
        requestID: input.requestID,
        decision: input.decision,
      });
    },
    async follow(sessionID, signal, onEvent, onSettled) {
      const ensured = await ensureClient();
      if (!ensured) return;
      const controller = new AbortController();
      followers.add(controller);
      const abort = () => controller.abort();
      signal.addEventListener("abort", abort, { once: true });
      try {
        for await (const item of ensured.session.log({ sessionID, follow: true })) {
          if (controller.signal.aborted) break;
          const event = toHarnessEvent(item);
          if (event) onEvent(event);
          if (isTurnSettled(item)) onSettled?.();
        }
      } finally {
        signal.removeEventListener("abort", abort);
        followers.delete(controller);
      }
    },
  };
}

/**
 * Durable-log item → harness event. The item is a `SessionEvent.DurableLog`:
 * the type tag and the `data` payload are what the server writes, so the
 * mapping reads exactly those fields (see `packages/schema/src/session-event.ts`).
 */
export function toHarnessEvent(item: unknown): HarnessEvent | null {
  const { type, data } = frame(item);
  if (!type) return null;
  if (type === "session.text.delta") {
    const delta = field(data, "delta");
    return delta ? { type: "message.delta", text: delta } : null;
  }
  if (type === "session.reasoning.delta") {
    const delta = field(data, "delta");
    return delta ? { type: "reasoning.delta", text: delta } : null;
  }
  if (type === "session.execution.interrupted") {
    return { type: "status", text: "Interrupted" };
  }
  if (type === "session.execution.failed") {
    return { type: "session.error", message: structuredError(data) ?? "Session execution failed" };
  }
  return null;
}

/** True when the item ends a turn: the adapter keeps `sendTurn` pending until then. */
export function isTurnSettled(item: unknown): boolean {
  const { type } = frame(item);
  if (!type) return false;
  return (
    type === "session.execution.succeeded" ||
    type === "session.execution.failed" ||
    type === "session.execution.interrupted"
  );
}

function frame(item: unknown): { type: string | null; data: unknown } {
  if (typeof item !== "object" || item === null) return { type: null, data: undefined };
  const type = (item as { type?: unknown }).type;
  return { type: typeof type === "string" ? type : null, data: (item as { data?: unknown }).data };
}

function field(data: unknown, key: string): string | null {
  if (typeof data !== "object" || data === null) return null;
  const value = (data as Record<string, unknown>)[key];
  return typeof value === "string" && value.length > 0 ? value : null;
}

function structuredError(data: unknown): string | null {
  if (typeof data !== "object" || data === null) return null;
  const error = (data as { error?: unknown }).error;
  if (typeof error === "string") return error;
  if (typeof error === "object" && error !== null) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string") return message;
  }
  return null;
}
