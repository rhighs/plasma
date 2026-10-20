import { type ServerHarnessProvider } from "../../../features/sessions/model/session"
import { createSupercodeHarnessAdapter } from "../providers/supercode/supercodeAdapter"
import { createSupercodeTransport } from "../providers/supercode/supercodeTransport"
import { registerServerHarness } from "./registry"

const PROVIDERS: ServerHarnessProvider[] = ["claude", "codex"]

let registered = false

/**
 * Register the thin server bridge. A session must opt into this path
 * explicitly; provider names alone never make a legacy transcript runnable.
 */
export function ensureServerHarnessesRegistered(): void {
  if (registered) return
  for (const provider of PROVIDERS) {
    registerServerHarness(provider, createSupercodeHarnessAdapter(createSupercodeTransport(), provider))
  }
  registered = true
}
