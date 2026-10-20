import type { StreamOptions } from "./serve-streams.ts";

export function validateStreamOptions(options: StreamOptions): void {
  for (const value of [
    options.maxQueuedBytes ?? 1048576,
    options.maxListeners ?? 32,
  ]) {
    if (!Number.isSafeInteger(value) || value < 1) {
      throw new TypeError("invalid_limits");
    }
  }

  const diagnostics = options.maxDiagnostics ?? 100;

  if (!Number.isSafeInteger(diagnostics) || diagnostics < 0) {
    throw new TypeError("invalid_limits");
  }
}
