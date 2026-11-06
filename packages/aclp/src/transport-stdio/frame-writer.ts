import type { Writable } from "node:stream";
import { encodeFrame } from "../protocol/index.ts";

export type SendResult =
  | { kind: "queued" }
  | { kind: "dropped"; reason: "closed" | "queue_full" };

export class FrameWriter {
  private pendingBytes = 0;
  private closed = false;
  private limit = 65536;
  private output: Writable;
  private maxQueuedBytes: number;
  private onFailure: () => void;
  private idlers: (() => void)[] = [];

  constructor(output: Writable, maxQueuedBytes: number, onFailure: () => void) {
    this.output = output;
    this.maxQueuedBytes = maxQueuedBytes;
    this.onFailure = onFailure;

    if (!Number.isSafeInteger(maxQueuedBytes) || maxQueuedBytes < 1) {
      throw new TypeError("invalid_queue_limit");
    }
  }

  setLimit(limit: number): void {
    this.limit = limit;
  }

  send(message: unknown): SendResult {
    if (this.closed) {
      return { kind: "dropped", reason: "closed" };
    }

    const bytes = encodeFrame(message, { maxFrameBytes: this.limit });
    const bestEffort =
      message !== null &&
      typeof message === "object" &&
      "method" in message &&
      (message.method === "events/notify" ||
        message.method === "context/receipt");
    // Best-effort notifications cannot consume the final quarter reserved for control.
    const admissionLimit = bestEffort
      ? this.maxQueuedBytes -
        Math.min(65536, Math.floor(this.maxQueuedBytes / 4))
      : this.maxQueuedBytes;

    if (this.pendingBytes + bytes.byteLength > admissionLimit) {
      return { kind: "dropped", reason: "queue_full" };
    }

    this.pendingBytes += bytes.byteLength;

    try {
      this.output.write(bytes, (error) => {
        this.release(bytes.byteLength);

        if (error) {
          this.onFailure();
        }
      });
    } catch {
      this.release(bytes.byteLength);
      this.onFailure();
    }

    // Once write was attempted, acceptance is ambiguous even when the stream fails synchronously.
    return { kind: "queued" };
  }

  close(): void {
    this.closed = true;
  }

  idle(): Promise<void> {
    if (this.pendingBytes === 0) {
      return Promise.resolve();
    }

    return new Promise((resolve) => this.idlers.push(resolve));
  }

  private release(n: number): void {
    this.pendingBytes -= n;

    if (this.pendingBytes !== 0) {
      return;
    }

    for (const f of this.idlers.splice(0)) {
      f();
    }
  }
}
