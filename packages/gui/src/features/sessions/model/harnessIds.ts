/**
 * The harnesses this build ships. This is the single source both the session
 * model and stored-settings validation read, so a provider removed from the
 * build can never survive in localStorage and flow into a new session.
 */
export type HarnessId = "supercode" | "claude" | "codex";

export const HARNESSES: HarnessId[] = ["supercode", "claude", "codex"];

export function isHarnessId(value: unknown): value is HarnessId {
  return typeof value === "string" && (HARNESSES as readonly string[]).includes(value);
}
