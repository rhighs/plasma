import { isTauri } from "@tauri-apps/api/core"
import { ensureSupercodeRegistered } from "../providers/supercode/supercodeAdapter"

export async function registerBuiltinHarnesses(opts?: { native?: boolean }): Promise<void> {
  ensureSupercodeRegistered()
  if (!(opts?.native ?? (typeof isTauri === "function" && isTauri()))) return
  const { ensureClaudeRegistered } = await import("../providers/claude/claudeAdapter")
  const { ensureCodexRegistered } = await import("../providers/codex/codexAdapter")
  ensureClaudeRegistered()
  ensureCodexRegistered()
}
