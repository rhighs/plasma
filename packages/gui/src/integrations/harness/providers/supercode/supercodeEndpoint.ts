import { isTauri, invoke } from "@tauri-apps/api/core"

/**
 * A Supercode server this client can talk to. The desktop client never starts
 * one: the server is owned by the CLI/service, exactly as for the TUI and the
 * remote clients.
 */
export type SupercodeEndpoint = {
  url: string
  password: string
}

export type SupercodeEndpointSource = "explicit" | "service" | "none"

export type SupercodeEndpointState = {
  endpoint: SupercodeEndpoint | null
  source: SupercodeEndpointSource
  /** Present when a service registration exists but cannot be used. */
  error?: string
}

export const SUPERCODE_URL_KEY = "supercode.supercodeServerUrl"
export const SUPERCODE_PASSWORD_KEY = "supercode.supercodeServerPassword"

/**
 * Resolve the server exactly the way every other client does: an explicit
 * URL/password wins, otherwise the channel's service-registration file (read
 * natively, `~/.local/state/supercode/service-<channel>.json`), starting the
 * background service when none is live. If that fails the caller shows a
 * connect affordance; nothing is fabricated.
 */
export async function resolveSupercodeEndpoint(storage?: {
  getItem(key: string): string | null
}): Promise<SupercodeEndpointState> {
  const store = storage ?? (typeof localStorage === "undefined" ? undefined : localStorage)
  const url = store?.getItem(SUPERCODE_URL_KEY)?.trim()
  const password = store?.getItem(SUPERCODE_PASSWORD_KEY)?.trim()
  if (url && password) return { endpoint: { url, password }, source: "explicit" }

  if (typeof isTauri === "function" && isTauri()) {
    try {
      const response = await invoke<{ url?: string | null; password?: string | null } | null>(
        "supercode_service_endpoint",
      )
      if (response?.url && response.password) {
        return { endpoint: { url: response.url, password: response.password }, source: "service" }
      }
      return { endpoint: null, source: "none" }
    } catch (error) {
      return {
        endpoint: null,
        source: "none",
        error: error instanceof Error ? error.message : String(error),
      }
    }
  }
  return { endpoint: null, source: "none" }
}

/** HTTP Basic with the server's fixed username, the same shape as `Service.headers`. */
export function supercodeAuthorization(endpoint: SupercodeEndpoint): Record<string, string> {
  const credentials = `${"supercode"}:${endpoint.password}`
  return { authorization: `Basic ${base64(credentials)}` }
}

export function sameSupercodeEndpoint(left: SupercodeEndpoint | null, right: SupercodeEndpoint | null): boolean {
  if (!left || !right) return left === right
  return left.url === right.url && left.password === right.password
}

function base64(value: string): string {
  const bytes = new TextEncoder().encode(value)
  let binary = ""
  for (const byte of bytes) binary += String.fromCharCode(byte)
  return btoa(binary)
}
