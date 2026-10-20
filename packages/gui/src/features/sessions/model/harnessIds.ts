/**
 * The harnesses this build ships. This is the single source both the session
 * model and stored-settings validation read, so a provider removed from the
 * build can never survive in localStorage and flow into a new session.
 */
export type HarnessId = "supercode" | "claude" | "codex"

/**
 * An external CLI selected through the Supercode server rather than through
 * the desktop-owned legacy adapter. It deliberately stays separate from
 * `HarnessId`: a server-backed Codex session still presents as Codex in the
 * existing picker and transcript UI.
 */
export type ServerHarnessProvider = Extract<HarnessId, "claude" | "codex">

export const HARNESSES: HarnessId[] = ["supercode", "claude", "codex"]

export function isHarnessId(value: unknown): value is HarnessId {
  return typeof value === "string" && (HARNESSES as readonly string[]).includes(value)
}

export function isServerHarnessProvider(value: unknown): value is ServerHarnessProvider {
  return value === "claude" || value === "codex"
}
