import { validateStreamOptions } from "./stream-options.ts";
import type { Readable, Writable } from "node:stream";
import { ProtocolError, type DecodedFrame } from "../protocol/index.ts";
import { FrameReader } from "./frame-reader.ts";
import { FrameWriter, type SendResult } from "./frame-writer.ts";

export type ClosureReason =
  | "closed"
  | "eof"
  | "process_exit"
  | "io_error"
  | "protocol_error"
  | "queue_full";

export interface TransportClosure {
  readonly reason: ClosureReason;
  readonly code?: string;
}

export interface TransportLimits {
  readonly maxFrameBytes: number;
}

export interface DrainOptions {
  readonly drainTimeoutMs?: number;
}

export interface MessageTransport {
  readonly state: "open" | "closed";
  onFrame(listener: (frame: DecodedFrame) => void): () => void;
  onClosed(listener: (closure: TransportClosure) => void): () => void;
  send(message: unknown): SendResult;
  setLimits(limits: TransportLimits): void;
  close(reason?: ClosureReason, options?: DrainOptions): Promise<void>;
}

export interface StreamOptions {
  readonly maxQueuedBytes?: number;
  readonly maxListeners?: number;
  readonly maxDiagnostics?: number;
  readonly diagnostics?: (code: string) => void;
}

export function within(work: Promise<unknown>, ms: number): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, Math.max(0, ms));
    const done = (): void => {
      clearTimeout(timer);
      resolve();
    };
    work.then(done, done);
  });
}

export function serveStreams(
  input: Readable,
  output: Writable,
  options: StreamOptions = {},
): MessageTransport {
  validateStreamOptions(options);
  const reader = new FrameReader();
  const frames = new Set<(frame: DecodedFrame) => void>();
  const closures = new Set<(closure: TransportClosure) => void>();
  let closure: TransportClosure | undefined;
  let draining = false;
  let settle = (): void => {};
  const settled = new Promise<void>((resolve) => {
    settle = resolve;
  });
  let diagnosticCount = 0;
  const listenerLimit = options.maxListeners ?? 32;
  const diagnosticLimit = options.maxDiagnostics ?? 100;

  if (
    !Number.isSafeInteger(listenerLimit) ||
    listenerLimit < 1 ||
    !Number.isSafeInteger(diagnosticLimit) ||
    diagnosticLimit < 0
  ) {
    throw new TypeError("invalid_limits");
  }

  const diagnose = (code: string): void => {
    if (diagnosticCount++ < diagnosticLimit) {
      try {
        options.diagnostics?.(code);
      } catch {}
    }
  };
  const writer = new FrameWriter(
    output,
    options.maxQueuedBytes ?? 1048576,
    () => finish({ reason: "io_error" }),
  );

  function finish(value: TransportClosure): void {
    if (closure) {
      return;
    }

    closure = value;
    writer.close();
    input.pause();
    input.off("data", onData);
    input.off("end", onEnd);
    output.destroy();
    input.destroy();
    settle();

    for (const listener of closures) {
      try {
        listener(value);
      } catch {
        diagnose("listener_error");
      }
    }

    frames.clear();
    closures.clear();
  }

  function onData(chunk: unknown): void {
    if (closure) {
      return;
    }

    if (!(chunk instanceof Uint8Array)) {
      finish({ reason: "protocol_error", code: "non_byte_stream" });
      return;
    }

    try {
      reader.push(chunk, (frame) => {
        if (closure) {
          return;
        }

        for (const listener of frames) {
          if (closure) {
            break;
          }

          try {
            listener(frame);
          } catch {
            diagnose("listener_error");
          }
        }
      });
    } catch (error) {
      finish({
        reason: "protocol_error",
        code: error instanceof ProtocolError ? error.code : "invalid_frame",
      });
    }
  }

  function onEnd(): void {
    try {
      reader.end();
      finish({ reason: "eof" });
    } catch {
      finish({ reason: "protocol_error", code: "unterminated_frame" });
    }
  }

  function onInputClose(): void {
    if (!closure) {
      onEnd();
    }
  }

  function onOutputClose(): void {
    finish({ reason: "io_error" });
  }

  async function drain(value: TransportClosure, ms: number): Promise<void> {
    draining = true;
    const deadline = performance.now() + ms;
    const left = (): number => deadline - performance.now();
    writer.close();
    input.off("data", onData);
    input.off("end", onEnd);
    input.off("close", onInputClose);
    input.resume();
    await within(Promise.race([writer.idle(), settled]), left());
    output.off("close", onOutputClose);
    const flushed = new Promise<void>((resolve) => {
      output.once("finish", resolve);
      output.once("close", resolve);
    });

    try {
      output.end();
    } catch {}

    await within(Promise.race([flushed, settled]), left());
    finish(value);
  }

  input.on("error", () => finish({ reason: "io_error" }));
  output.on("error", () => finish({ reason: "io_error" }));
  input.on("end", onEnd);
  input.on("close", onInputClose);
  output.on("close", onOutputClose);
  input.pause();

  return {
    get state() {
      return closure || draining ? "closed" : "open";
    },

    onFrame(listener) {
      if (closure) {
        return () => {};
      }

      if (frames.size >= listenerLimit) {
        throw new TypeError("listener_limit");
      }

      frames.add(listener);

      if (frames.size === 1) {
        input.on("data", onData);
        input.resume();
      }

      return () => {
        frames.delete(listener);

        if (frames.size === 0) {
          input.pause();
          input.off("data", onData);
        }
      };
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

      if (closures.size >= listenerLimit) {
        throw new TypeError("listener_limit");
      }

      closures.add(listener);

      return () => {
        closures.delete(listener);
      };
    },

    send(message) {
      return writer.send(message);
    },

    setLimits(limits) {
      if (closure) {
        throw new ProtocolError("transport_closed");
      }

      try {
        reader.setLimit(limits.maxFrameBytes);
        writer.setLimit(limits.maxFrameBytes);
      } catch (error) {
        finish({ reason: "protocol_error", code: "invalid_limits" });
        throw error;
      }
    },

    async close(reason = "closed", options = {}) {
      const ms = options.drainTimeoutMs ?? 0;

      if (closure || draining || ms <= 0) {
        finish({ reason });
        await settled;
        return;
      }

      await drain({ reason }, ms);
    },
  };
}

export function serveStdio(options: StreamOptions = {}): MessageTransport {
  return serveStreams(process.stdin, process.stdout, options);
}
