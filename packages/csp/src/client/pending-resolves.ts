import { rejectedItems } from "./rejected-items.ts";
import { randomUUID } from "node:crypto";
import {
  resolveMapping,
  resolveResultMapping,
  itemScopeAuthorized,
  type NegotiatedConnection,
  type ResolveInput,
  type DecodedFrame,
  type ContextReceipt,
} from "../protocol/index.ts";
import type { MessageTransport } from "../transport-stdio/index.ts";
import {
  duration,
  type ContextFailure,
  type ResolveOptions,
  type ResolveResult,
} from "./client-contract.ts";

interface Pending {
  readonly id: string;
  readonly input: ResolveInput;
  readonly finish: (result: ResolveResult) => void;
  readonly signal: AbortSignal | undefined;
  readonly abort: () => void;
  timer: ReturnType<typeof setTimeout>;
  issued: boolean;
  sending: boolean;
  deferred: ContextFailure | undefined;
  response: DecodedFrame | undefined;
  settled: boolean;
  deadline: number;
}

export class PendingResolves {
  private readonly waiting: Pending[] = [];
  private readonly live = new Map<string, Pending>();
  private readonly models = new Set<string>();
  private stopped = false;
  private dispatching = false;
  private readonly connection: NegotiatedConnection;
  private readonly transport: MessageTransport;
  private readonly maxPending: number;

  constructor(
    connection: NegotiatedConnection,
    transport: MessageTransport,
    maxPending: number,
  ) {
    this.connection = connection;
    this.transport = transport;
    this.maxPending = maxPending;
  }

  resolve(
    input: ResolveInput,
    options: ResolveOptions,
  ): Promise<ResolveResult> {
    const queueTimeout = duration(options.queueTimeoutMs ?? 5000);
    duration(input.timeoutMs);

    if (this.stopped) {
      return Promise.resolve({
        kind: "not_issued",
        failure: { kind: "transport", reason: "closed" },
      });
    }

    if (
      this.models.has(input.modelRequestId) ||
      this.waiting.length >= this.maxPending
    ) {
      return Promise.resolve({
        kind: "not_issued",
        failure: { kind: "resource_exhausted", reason: "pending_limit" },
      });
    }

    if (options.signal?.aborted) {
      return Promise.resolve({
        kind: "not_issued",
        failure: { kind: "cancelled" },
      });
    }

    return new Promise((resolve) => {
      const id = randomUUID();
      const pending: Pending = {
        id,
        input,
        finish: resolve,
        signal: options.signal,
        abort: () => this.cancel(pending, { kind: "cancelled" }),
        timer: setTimeout(
          () => this.cancel(pending, { kind: "timeout" }),
          queueTimeout,
        ),
        issued: false,
        sending: false,
        deferred: undefined,
        response: undefined,
        settled: false,
        deadline: Infinity,
      };

      this.models.add(input.modelRequestId);
      this.waiting.push(pending);
      options.signal?.addEventListener("abort", pending.abort, { once: true });
      this.pump();
    });
  }

  private settle(pending: Pending, result: ResolveResult): void {
    if (pending.settled) {
      return;
    }

    pending.settled = true;
    clearTimeout(pending.timer);
    pending.signal?.removeEventListener("abort", pending.abort);
    this.live.delete(pending.id);
    const index = this.waiting.indexOf(pending);

    if (index >= 0) {
      this.waiting.splice(index, 1);
    }

    this.models.delete(pending.input.modelRequestId);

    pending.finish(result);
    this.pump();
  }

  private fail(
    pending: Pending,
    failure: ContextFailure,
    origin: "local" | "response" = "local",
    rejected: ContextReceipt["items"] = [],
  ): void {
    if (pending.sending) {
      pending.deferred = failure;
      return;
    }

    this.settle(
      pending,
      pending.issued
        ? {
            kind: "failed",
            requestId: pending.id,
            connectionId: this.connection.connectionId,
            failure,
            origin,
            rejectedItems: rejected,
          }
        : { kind: "not_issued", failure },
    );
  }

  private cancel(pending: Pending, failure: ContextFailure): void {
    if (pending.settled) {
      return;
    }

    const wasDispatching = this.dispatching;
    this.dispatching = true;
    const issued = pending.issued;
    this.fail(pending, failure);

    if (
      issued &&
      this.connection.accepted.profiles.includes("cancellation-v1")
    ) {
      try {
        this.transport.send({
          jsonrpc: "2.0",
          method: "$/cancelRequest",
          params: {
            connection_id: this.connection.connectionId,
            request_id: pending.id,
            reason: failure.kind === "timeout" ? "timeout" : "caller_cancelled",
          },
        });
      } catch {}
    }

    this.dispatching = wasDispatching;
    setImmediate(() => this.pump());
  }

  private pump(): void {
    if (this.dispatching || this.stopped) {
      return;
    }

    this.dispatching = true;

    try {
      while (
        !this.stopped &&
        this.live.size < this.connection.limits.maxInflightResolves
      ) {
        const pending = this.waiting.shift();

        if (!pending) {
          break;
        }

        clearTimeout(pending.timer);
        this.live.set(pending.id, pending);
        pending.sending = true;
        pending.deadline = performance.now() + pending.input.timeoutMs;

        try {
          const sent = this.transport.send({
            jsonrpc: "2.0",
            id: pending.id,
            method: "context/resolve",
            params: resolveMapping.toWire({
              ...pending.input,
              connectionId: this.connection.connectionId,
            }),
          });
          pending.issued = sent.kind === "queued";
          pending.sending = false;

          if (pending.deferred) {
            this.fail(pending, pending.deferred);
            continue;
          }

          if (sent.kind === "dropped") {
            this.fail(pending, {
              kind:
                sent.reason === "closed" ? "transport" : "resource_exhausted",
              reason: sent.reason,
            });
            continue;
          }

          if (pending.response) {
            this.response(pending.response);

            if (pending.settled) {
              continue;
            }
          }

          pending.timer = setTimeout(
            () => this.cancel(pending, { kind: "timeout" }),
            Math.max(1, pending.deadline - performance.now()),
          );
        } catch {
          pending.sending = false;
          this.fail(pending, {
            kind: "protocol",
            code: -32602,
            reason: "outbound_frame",
          });
        }
      }
    } finally {
      this.dispatching = false;
    }
  }

  response(frame: DecodedFrame): void {
    const message = frame.message;

    if (!("id" in message) || typeof message.id !== "string") {
      return;
    }

    const pending = this.live.get(message.id);

    if (!pending) {
      return;
    }

    if (pending.sending) {
      pending.response = frame;
      return;
    }

    if (performance.now() >= pending.deadline) {
      this.cancel(pending, { kind: "timeout" });
      return;
    }

    if ("error" in message) {
      const code = message.error.code;
      this.fail(
        pending,
        code === -32003
          ? { kind: "cancelled" }
          : code === -32006
            ? { kind: "timeout" }
            : code === -32004
              ? { kind: "denied", reason: "scope_denied" }
              : code === -32005
                ? { kind: "resource_exhausted", reason: "remote_limit" }
                : { kind: "protocol", code, reason: "remote_error" },
        "response",
      );

      return;
    }

    if (!("result" in message)) {
      return;
    }

    try {
      const result = resolveResultMapping.fromWire(message.result);

      if (
        result.items.length > pending.input.budget.maxItems ||
        frame.itemsArrayBytes === undefined ||
        frame.itemsArrayBytes > pending.input.budget.maxBytes
      ) {
        throw new Error();
      }

      if (
        result.items.some(
          (item) => !itemScopeAuthorized(item.scope, pending.input),
        )
      ) {
        this.fail(
          pending,
          { kind: "denied", reason: "item_scope" },
          "response",
          rejectedItems(message.result, pending.input),
        );
        return;
      }

      const counts = new Map<string, number>();

      for (const item of result.items) {
        counts.set(item.id, (counts.get(item.id) ?? 0) + 1);
      }

      if ([...counts.values()].some((count) => count > 1)) {
        this.fail(
          pending,
          {
            kind: "protocol",
            code: -32602,
            reason: "duplicate_items",
          },
          "response",
          rejectedItems(message.result, pending.input),
        );
        return;
      }

      this.settle(pending, {
        kind: "resolved",
        requestId: pending.id,
        connectionId: this.connection.connectionId,
        items: result.items,
      });
    } catch {
      this.fail(
        pending,
        {
          kind: "protocol",
          code: -32602,
          reason: "invalid_result",
        },
        "response",
        rejectedItems(message.result, pending.input),
      );
    }
  }

  stale(sessionId: string): void {
    const wasDispatching = this.dispatching;
    this.dispatching = true;

    try {
      for (const pending of [...this.live.values(), ...this.waiting]) {
        if (pending.input.sessionId === sessionId) {
          this.fail(pending, { kind: "stale" });
        }
      }
    } finally {
      this.dispatching = wasDispatching;
    }

    this.pump();
  }

  close(reason: string): void {
    this.stopped = true;

    for (const pending of [...this.live.values(), ...this.waiting]) {
      this.fail(pending, { kind: "transport", reason });
    }
  }
}
