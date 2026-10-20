import { createHash } from "node:crypto";
import {
  canonicalValue,
  idSchema,
  scopeSchema,
  changeMapping,
  eventMapping,
  eventAuthorized,
  receiptMapping,
  resolveMapping,
  manifestMapping,
  resolveAuthorized,
  sameScope,
  validateMessage,
  type Manifest,
  type ContextChange,
  type NegotiatedConnection,
  type Scope,
  type DecodedFrame,
} from "../protocol/index.ts";
import type { MessageTransport } from "../transport-stdio/index.ts";
import {
  capacity,
  configuration,
  ConfigurationError,
  duration,
  type ClientOptions,
  type ContextClient,
  type ConnectionClosure,
  type InitializeOffer,
} from "./client-contract.ts";
import { prepareOffer, negotiate } from "./negotiate.ts";
import { PendingResolves } from "./pending-resolves.ts";

export async function connectClient(
  manifest: Manifest,
  transport: MessageTransport,
  offer: InitializeOffer,
  options: ClientOptions = {},
): Promise<ContextClient> {
  const maxPending = capacity(options.maxPending ?? 32);
  const maxRecords = capacity(options.maxRecords ?? 10000);
  const maxChanges = capacity(options.maxChangesPerSecond ?? 100);
  const manifestSnapshot = configuration(() =>
    manifestMapping.fromWire(manifestMapping.toWire(manifest)),
  );
  const params = prepareOffer(manifestSnapshot, offer);
  const negotiation = await negotiate(
    manifestSnapshot,
    transport,
    params,
    options,
  );
  negotiation.release();

  return readyClient(
    negotiation.connection,
    transport,
    options,
    maxPending,
    maxRecords,
    maxChanges,
    negotiation.buffered,
  );
}

function readyClient(
  connection: NegotiatedConnection,
  transport: MessageTransport,
  options: ClientOptions,
  maxPending: number,
  maxRecords: number,
  maxChanges: number,
  buffered: readonly DecodedFrame[],
): ContextClient {
  const pending = new PendingResolves(connection, transport, maxPending);
  let state: "ready" | "closing" | "closed" = "ready";
  let closure: ConnectionClosure | undefined;
  const closedListeners = new Set<(closure: ConnectionClosure) => void>();
  const changeListeners = new Set<(change: ContextChange) => void>();
  const sessions = new Map<string, Scope | undefined>();
  const ended = new Set<string>();
  const changes = new Map<string, string>();
  const events = new Map<string, string>();
  const receipts = new Map<string, string>();
  const sequences = new Map<string, number>();
  let offFrame = (): void => {};
  let offClose = (): void => {};
  let diagnostics = 0;
  let windowStart = performance.now();
  let changeCount = 0;

  function diagnose(code: string): void {
    if (diagnostics++ < 100) {
      try {
        options.diagnostics?.(code);
      } catch {}
    }
  }

  function finish(reason: string): void {
    if (closure) {
      return;
    }

    state = "closed";
    closure = { connectionId: connection.connectionId, reason };
    pending.close(reason);
    offFrame();
    offClose();
    options.signal?.removeEventListener("abort", abort);

    for (const listener of closedListeners) {
      try {
        listener(closure);
      } catch {
        diagnose("listener_error");
      }
    }

    closedListeners.clear();
    changeListeners.clear();
    sessions.clear();
    changes.clear();
    events.clear();
    receipts.clear();
    sequences.clear();
    ended.clear();
  }

  function fence(reason: string): void {
    if (state !== "ready") {
      return;
    }

    state = "closing";
    pending.close(reason);
    void transport.close(
      reason === "queue_full" ? "queue_full" : "protocol_error",
    );
    finish(reason);
  }

  function abort(): void {
    fence("cancelled");
  }

  function observe(id: string, scope?: Scope): boolean {
    if (!sessions.has(id) && sessions.size >= maxRecords) {
      fence("session_limit");
      return false;
    }

    const old = sessions.get(id);

    if (old && scope && !sameScope(old, scope)) {
      return false;
    }

    sessions.set(id, scope ?? old);

    return true;
  }

  function changed(change: ContextChange): void {
    if (
      state !== "ready" ||
      !connection.accepted.profiles.includes("changes-v1") ||
      change.connectionId !== connection.connectionId ||
      !sessions.has(change.sessionId) ||
      ended.has(change.sessionId)
    ) {
      fence("invalid_change");
      return;
    }

    const hash = createHash("sha256")
      .update(canonicalValue(change))
      .digest("hex");
    const previous = changes.get(change.changeId);

    if (previous !== undefined) {
      if (previous !== hash) {
        fence("changed_duplicate");
      }

      return;
    }

    const now = performance.now();

    if (now - windowStart >= 1000) {
      windowStart = now;
      changeCount = 0;
    }

    if (++changeCount > maxChanges || changes.size >= maxRecords) {
      fence("change_limit");
      return;
    }

    changes.set(change.changeId, hash);

    // Synchronous callbacks fence prepared host work before promise continuations can run.
    for (const listener of changeListeners) {
      try {
        listener(structuredClone(change));
      } catch {
        diagnose("change_listener_error");
        fence("change_listener_error");

        return;
      }
    }

    pending.stale(change.sessionId);
  }

  function receive(frame: DecodedFrame): void {
    if (state !== "ready") {
      return;
    }

    const validation = validateMessage(frame.message);

    if (validation.kind === "close") {
      fence(validation.reason);
      return;
    }

    if (validation.kind === "response") {
      pending.response(frame);
      return;
    }

    if (
      validation.kind === "valid" &&
      validation.message.method === "context/changed"
    ) {
      changed(changeMapping.fromWire(validation.message.params));
    } else if (validation.kind === "reject") {
      try {
        transport.send({
          jsonrpc: "2.0",
          id: validation.id,
          error: { code: validation.code, message: "Unsupported request" },
        });
      } catch {
        fence("outbound_frame");
      }
    } else if (validation.kind === "ignore" && validation.diagnostic) {
      diagnose(validation.diagnostic);
    }
  }

  for (const frame of buffered) {
    receive(frame);
  }

  offFrame = transport.onFrame(receive);
  offClose = transport.onClosed((c) => finish(c.reason));

  if (closure) {
    offFrame();
    offClose();
  }

  options.signal?.addEventListener("abort", abort, { once: true });

  if (options.signal?.aborted) {
    abort();
  }

  return {
    get negotiated() {
      return structuredClone(connection);
    },

    get state() {
      return state;
    },

    onClosed(listener) {
      if (closure) {
        try {
          listener(closure);
        } catch {
          diagnose("listener_error");
        }

        return () => {};
      }

      if (closedListeners.size >= 32) {
        throw new ConfigurationError("listener_limit");
      }

      closedListeners.add(listener);

      return () => {
        closedListeners.delete(listener);
      };
    },

    onChanged(listener) {
      if (state !== "ready") {
        return () => {};
      }

      if (changeListeners.size >= 32) {
        throw new ConfigurationError("listener_limit");
      }

      changeListeners.add(listener);

      return () => {
        changeListeners.delete(listener);
      };
    },

    resolve(input, resolveOptions = {}) {
      const wire = configuration(() =>
        resolveMapping.toWire({
          ...input,
          connectionId: connection.connectionId,
        }),
      );
      // Opaque JSON validation is nontransforming; own the queued input now.
      const snapshot = structuredClone(resolveMapping.fromWire(wire));
      duration(snapshot.timeoutMs);
      duration(resolveOptions.queueTimeoutMs ?? 5000);

      if (!resolveAuthorized(wire, connection) || ended.has(input.sessionId)) {
        return Promise.resolve({
          kind: "not_issued",
          failure: { kind: "denied", reason: "unauthorized_request" },
        });
      }

      if (state !== "ready") {
        return Promise.resolve({
          kind: "not_issued",
          failure: { kind: "transport", reason: "closed" },
        });
      }

      if (!observe(snapshot.sessionId, snapshot.scope)) {
        return Promise.resolve({
          kind: "not_issued",
          failure: { kind: "denied", reason: "session_binding" },
        });
      }

      return pending.resolve(snapshot, resolveOptions);
    },

    bindSession(sessionId, scope) {
      const id = configuration(() => idSchema.parse(sessionId));
      const binding = configuration(() => scopeSchema.parse(scope));

      if (
        state !== "ready" ||
        ended.has(id) ||
        (binding.kind === "session" && binding.id !== id) ||
        !connection.accepted.scopes.some((s) => sameScope(s, binding)) ||
        !observe(id, binding)
      ) {
        throw new ConfigurationError("session_binding");
      }
    },

    notifyEvent(event) {
      const wire = configuration(() =>
        eventMapping.toWire({ connectionId: connection.connectionId, event }),
      );

      if (!connection.accepted.profiles.includes("events-v1")) {
        return { kind: "unsupported" };
      }

      if (
        !eventAuthorized(wire.event, connection, sessions.get(event.sessionId))
      ) {
        throw new ConfigurationError("event_denied");
      }

      if (state !== "ready") {
        return { kind: "dropped", reason: "closed" };
      }

      const hash = createHash("sha256")
        .update(canonicalValue(wire.event))
        .digest("hex");
      const previous = events.get(event.eventId);

      if (previous !== undefined) {
        if (previous !== hash) {
          throw new ConfigurationError("event_duplicate");
        }

        return { kind: "queued" };
      }

      if (
        ended.has(event.sessionId) ||
        event.sequence <= (sequences.get(event.sessionId) ?? 0)
      ) {
        throw new ConfigurationError("event_sequence");
      }

      if (events.size >= maxRecords || !observe(event.sessionId)) {
        fence("event_limit");
        return { kind: "dropped", reason: "closed" };
      }

      const result = configuration(() =>
        transport.send({
          jsonrpc: "2.0",
          method: "events/notify",
          params: wire,
        }),
      );

      if (result.kind === "queued") {
        events.set(event.eventId, hash);
        sequences.set(event.sessionId, event.sequence);

        if (event.type === "session.ended") {
          ended.add(event.sessionId);
          pending.stale(event.sessionId);
        }
      }

      return result;
    },

    notifyReceipt(receipt) {
      const wire = configuration(() => receiptMapping.toWire(receipt));

      if (state !== "ready") {
        return { kind: "dropped", reason: "closed" };
      }

      if (
        receipt.connectionId !== connection.connectionId ||
        !sessions.has(receipt.sessionId)
      ) {
        throw new ConfigurationError("receipt_connection");
      }

      const hash = createHash("sha256")
        .update(canonicalValue(wire))
        .digest("hex");
      const previous = receipts.get(receipt.receiptId);

      if (previous !== undefined) {
        if (previous !== hash) {
          throw new ConfigurationError("receipt_duplicate");
        }

        return { kind: "queued" };
      }

      if (receipts.size >= maxRecords) {
        fence("receipt_limit");
        return { kind: "dropped", reason: "closed" };
      }

      const result = configuration(() =>
        transport.send({
          jsonrpc: "2.0",
          method: "context/receipt",
          params: wire,
        }),
      );

      if (result.kind === "queued") {
        receipts.set(receipt.receiptId, hash);
      }

      return result;
    },

    async close(closeOptions = {}) {
      if (
        closeOptions.drainTimeoutMs !== undefined &&
        closeOptions.drainTimeoutMs !== 0
      ) {
        duration(closeOptions.drainTimeoutMs);
      }

      if (state === "closed") {
        return;
      }

      state = "closing";
      pending.close("closed");
      await transport.close();
      finish("closed");
    },
  };
}
