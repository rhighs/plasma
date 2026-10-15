import os from "node:os"
import path from "node:path"

export const PLUGIN_ID = "supercode-browser"

/**
 * Fixed loopback port for the extension bridge.
 * Override with SUPERCODE_BROWSER_PORT (0 = ephemeral port, used by tests).
 */
export const DEFAULT_PORT = 47389

/**
 * Extension ID derived from the public key pinned in extension/manifest.json ("key").
 * It is stable across unpacked loads. The matching private key is extension/key.pem
 * (gitignored, only needed if we ever package a CRX).
 */
export const EXTENSION_ID = "moobnapcoklddmjmhbgpmpibpmjfimdd"

export const EXTENSION_ORIGIN = `chrome-extension://${EXTENSION_ID}`

export function bridgePort(): number {
  const raw = process.env.SUPERCODE_BROWSER_PORT
  if (raw === undefined) return DEFAULT_PORT
  const port = Number(raw)
  return Number.isInteger(port) && port >= 0 && port < 65536 ? port : DEFAULT_PORT
}

/**
 * Owner record shared by every Supercode location on this machine: whoever holds
 * the bridge port writes it, other locations read it to forward their calls.
 * Override with SUPERCODE_BROWSER_STATE_FILE (used by tests).
 */
export function stateFile(): string {
  const override = process.env.SUPERCODE_BROWSER_STATE_FILE
  if (override) return override
  return path.join(os.homedir(), ".local", "share", "supercode", "browser-bridge-owner.json")
}
