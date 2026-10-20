// The subpath, not the package root: this module is pure and a test imports it,
// while the barrel pulls in every screen and with them React Native.
import { notificationPath } from "@supercode/remote-ui/paths"

/**
 * A payload carries `{machine_id, session_id, kind}` and nothing else, so the route is derived here.
 * Anything else is rejected: a payload this app did not write is not something to navigate on.
 */
export function routeFor(data: unknown): string | undefined {
  if (typeof data !== "object" || data === null) return undefined
  if (!("kind" in data) || !("machine_id" in data) || !("session_id" in data)) return undefined
  const kind = data.kind
  const machine = data.machine_id
  const session = data.session_id
  if (typeof machine !== "string" || typeof session !== "string") return undefined
  if (kind !== "approval" && kind !== "finished" && kind !== "failed") return undefined
  return notificationPath({ machine_id: machine, session_id: session, kind })
}
