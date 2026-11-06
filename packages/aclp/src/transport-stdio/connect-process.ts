import { validateStreamOptions } from "./stream-options.ts";
import { spawn } from "node:child_process";
import { isAbsolute } from "node:path";
import {
  serveStreams,
  within,
  type MessageTransport,
  type StreamOptions,
} from "./serve-streams.ts";

export interface ProcessOptions extends StreamOptions {
  readonly command: string;
  readonly args: readonly string[];
  readonly cwd: string;
  readonly env: Readonly<Record<string, string>>;
  readonly killTimeoutMs?: number;
  readonly maxStderrBytes?: number;
  readonly stderr?: (chunk: Uint8Array) => void;
}

export class ProcessStartError extends Error {
  constructor() {
    super("process_start_failed");
    this.name = "ProcessStartError";
  }
}

export async function connectProcess(
  options: ProcessOptions,
): Promise<MessageTransport> {
  if (
    !options.command ||
    !isAbsolute(options.cwd) ||
    options.env === undefined ||
    !Array.isArray(options.args)
  ) {
    throw new TypeError("invalid_process_options");
  }

  validateStreamOptions(options);
  const killTimeout = options.killTimeoutMs ?? 1000;
  const stderrLimit = options.maxStderrBytes ?? 8192;

  if (
    !Number.isSafeInteger(killTimeout) ||
    killTimeout < 0 ||
    killTimeout > 60000 ||
    !Number.isSafeInteger(stderrLimit) ||
    stderrLimit < 0
  ) {
    throw new TypeError("invalid_limits");
  }

  const env: Record<string, string> = Object.create(null);

  for (const [key, value] of Object.entries(options.env)) {
    if (
      typeof value !== "string" ||
      key.includes("=") ||
      key.includes(String.fromCharCode(0)) ||
      value.includes(String.fromCharCode(0))
    ) {
      throw new TypeError("invalid_environment");
    }

    env[key] = value;
  }

  const child = spawn(options.command, [...options.args], {
    cwd: options.cwd,
    env,
    shell: false,
    stdio: ["pipe", "pipe", "pipe"],
  });
  let transport: MessageTransport | undefined;
  let exited = false;
  let draining = false;
  let stderrBytes = 0;
  let terminateTimer: ReturnType<typeof setTimeout> | undefined;
  const reaped = new Promise<void>((resolve) =>
    child.once("close", () => {
      exited = true;

      if (terminateTimer) {
        clearTimeout(terminateTimer);
      }

      resolve();
    }),
  );
  const started = new Promise<void>((resolve, reject) => {
    child.once("spawn", resolve);
    child.on("error", () => {
      void transport?.close("io_error");
      reject(new ProcessStartError());
    });
  });

  function terminate(): void {
    child.stdin.destroy();
    child.stdout.destroy();
    child.stderr.destroy();

    if (exited || terminateTimer) {
      return;
    }

    terminateTimer = setTimeout(() => {
      if (!exited) {
        child.kill("SIGKILL");
      }
    }, killTimeout);
  }

  try {
    transport = serveStreams(child.stdout, child.stdin, options);
    const connected = transport;
    child.stderr.on("data", (chunk: unknown) => {
      if (!(chunk instanceof Uint8Array)) {
        return;
      }

      const before = stderrBytes;
      stderrBytes = Math.min(stderrLimit, stderrBytes + chunk.byteLength);

      if (stderrBytes > before) {
        try {
          options.stderr?.(chunk.subarray(0, stderrBytes - before));
        } catch {}
      }

      if (before < stderrLimit && stderrBytes === stderrLimit) {
        try {
          options.diagnostics?.("stderr_limit_reached");
        } catch {}
      }
    });
    child.stderr.on("error", () => {});
    child.once("exit", () => {
      exited = true;
      void connected.close("process_exit");
    });

    connected.onClosed(() => {
      if (!draining) {
        terminate();
      }
    });
    await started;

    return {
      ...connected,

      get state() {
        return connected.state;
      },

      async close(reason, closeOptions = {}) {
        const ms = closeOptions.drainTimeoutMs ?? 0;

        if (ms > 0 && connected.state === "open") {
          const deadline = performance.now() + ms;
          draining = true;
          await connected.close(reason, closeOptions);
          await within(reaped, deadline - performance.now());
          draining = false;
          terminate();
        } else {
          await connected.close(reason);
        }

        await reaped;
      },
    };
  } catch (error) {
    terminate();
    await started.catch(() => {});
    await reaped;
    throw error;
  }
}
