import { Connection } from "@supercode/remote-client"

const invalidOrigin = "EXPO_PUBLIC_CONTROL_URL must be a credential-free HTTPS origin"
const loopbackOrigin = "EXPO_PUBLIC_CONTROL_URL must not use an IPv4 or IPv6 loopback origin"

/**
 * The native app can hold a SecureStore bearer token, so its control plane must
 * be one canonical HTTPS origin that a phone can actually reach.
 */
export function nativeControlPlaneOrigin(value: string) {
  let url: URL
  try {
    url = new URL(value)
  } catch {
    throw new Error(invalidOrigin)
  }
  if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash || url.pathname !== "/")
    throw new Error(invalidOrigin)
  if (isLoopback(url.hostname)) throw new Error(loopbackOrigin)
  return url.origin
}

/**
 * Fetches from the native bearer client cannot leave the configured origin or
 * follow a redirect to one. `Http.make` attaches its token before this reaches
 * the platform fetch implementation.
 */
export function nativeControlPlaneFetch(
  origin: string,
  platformFetch: typeof globalThis.fetch,
): typeof globalThis.fetch {
  const expected = nativeControlPlaneOrigin(origin)
  return Object.assign(
    (request: Parameters<typeof globalThis.fetch>[0], init?: Parameters<typeof globalThis.fetch>[1]) => {
      const target = new URL(request instanceof Request ? request.url : String(request), expected)
      if (target.origin !== expected) throw new Error("Control-plane request crossed the configured origin")
      return platformFetch(request, { ...init, credentials: "omit", redirect: "error" })
    },
    { preconnect: platformFetch.preconnect },
  )
}

export function nativeControlPlaneSocket(
  origin: string,
  platformOpen: (url: string) => Connection.SocketLike = Connection.openSocket,
): (url: string) => Connection.SocketLike {
  const expected = new URL(nativeControlPlaneOrigin(origin))
  return (url) => {
    const target = new URL(url)
    if (
      target.protocol !== "wss:" ||
      target.host !== expected.host ||
      target.username ||
      target.password ||
      target.hash
    )
      throw new Error("Control-plane socket crossed the configured origin")
    return platformOpen(url)
  }
}

function isLoopback(value: string) {
  const host = value
    .toLowerCase()
    .replace(/^\[|\]$/g, "")
    .replace(/\.+$/, "")
  if (host === "localhost" || host === "::1" || /^127(?:\.\d{1,3}){3}$/.test(host)) return true
  if (!host.startsWith("::ffff:")) return false

  const mapped = host.slice("::ffff:".length)
  if (/^127(?:\.\d{1,3}){3}$/.test(mapped)) return true
  const parts = mapped.split(":")
  if (parts.length !== 2 || !parts.every((part) => /^[0-9a-f]{1,4}$/.test(part))) return false
  const first = Number.parseInt(parts[0], 16)
  return first >= 0x7f00 && first <= 0x7fff
}
