import { invoke } from "@tauri-apps/api/core"
import type { WindowTransferPayload } from "./windowTransfer"

let transferPromise: Promise<WindowTransferPayload | null> | null = null

/** One take per webview, so React StrictMode's double-mount reuses the same promise. */
export function loadWindowTransfer(): Promise<WindowTransferPayload | null> {
  if (!transferPromise) {
    transferPromise = invoke<string | null>("take_window_transfer")
      .then((raw) => (raw ? (JSON.parse(raw) as WindowTransferPayload) : null))
      .catch(() => null)
  }
  return transferPromise
}
