import { ensureSupercodeRegistered } from "../providers/supercode/supercodeAdapter";
import { ensureClaudeRegistered } from "../providers/claude/claudeAdapter";
import { ensureCodexRegistered } from "../providers/codex/codexAdapter";

/** Register all known live harness adapters. Idempotent. */
export function registerBuiltinHarnesses(): void {
  ensureSupercodeRegistered();
  ensureClaudeRegistered();
  ensureCodexRegistered();
}
