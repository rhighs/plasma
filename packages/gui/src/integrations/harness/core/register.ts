import { isTauri } from "@tauri-apps/api/core"
import { ensureSupercodeRegistered } from "../providers/supercode/supercodeAdapter"
import { ensureClaudeRegistered } from "../providers/claude/claudeAdapter"
import { ensureCodexRegistered } from "../providers/codex/codexAdapter"

export function registerBuiltinHarnesses(opts?: { native?: boolean }): void {
  ensureSupercodeRegistered()
  if (!(opts?.native ?? (typeof isTauri === "function" && isTauri()))) return
  ensureClaudeRegistered()
  ensureCodexRegistered()
}
