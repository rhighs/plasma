import os from "node:os"
import path from "node:path"

export const PLUGIN_ID = "supercode-browser"

/** Loopback port for the extension bridge; SUPERCODE_BROWSER_PORT overrides it (0 = ephemeral, tests). */
export const DEFAULT_PORT = 47389

/** Stable across unpacked loads (pinned by the manifest "key"); extension/key.pem is only needed to package a CRX. */
export const EXTENSION_ID = "moobnapcoklddmjmhbgpmpibpmjfimdd"

export const EXTENSION_ORIGIN = `chrome-extension://${EXTENSION_ID}`

export function bridgePort(): number {
  const raw = process.env.SUPERCODE_BROWSER_PORT
  if (raw === undefined) return DEFAULT_PORT
  const port = Number(raw)
  return Number.isInteger(port) && port >= 0 && port < 65536 ? port : DEFAULT_PORT
}

/** Bridge owner record shared by all Supercode locations on this machine; SUPERCODE_BROWSER_STATE_FILE overrides it (tests). */
export function stateFile(): string {
  const override = process.env.SUPERCODE_BROWSER_STATE_FILE
  if (override) return override
  return path.join(os.homedir(), ".local", "share", "supercode", "browser-bridge-owner.json")
}
