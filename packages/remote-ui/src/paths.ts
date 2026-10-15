/**
 * The URL vocabulary the two clients share.
 *
 * A session URL is the only handoff primitive they must agree on: a link, a
 * notification tap and a browser refresh all have to land on the same screen
 * with the same parameters, on either platform. Deriving every path from these
 * functions is what keeps that agreement true when a route moves.
 */

export function sessionPath(machineID: string, sessionID: string): string {
  return `/machine/${encodeURIComponent(machineID)}/session/${encodeURIComponent(sessionID)}`
}

export function diffPath(machineID: string, sessionID: string): string {
  return `${sessionPath(machineID, sessionID)}/diff`
}

/**
 * The approvals inbox, optionally filtered to one machine and session.
 *
 * Filtering rather than a dedicated route is what lets one notification carry
 * `{machine_id, session_id, kind}` and nothing else: the payload names its
 * destination, the destination resolves what to show.
 */
export function inboxPath(filter: { readonly machineID?: string; readonly sessionID?: string } = {}): string {
  const query = new URLSearchParams()
  if (filter.machineID !== undefined) query.set("machine", filter.machineID)
  if (filter.sessionID !== undefined) query.set("session", filter.sessionID)
  const suffix = query.toString()
  return suffix === "" ? "/inbox" : `/inbox?${suffix}`
}

/** The two notification triggers agreed in the product plan. */
export type NotificationKind = "approval" | "finished" | "failed"

export interface NotificationData {
  readonly machine_id: string
  readonly session_id: string
  readonly kind: NotificationKind
}

/**
 * Where a notification tap lands. An approval has to be actionable, so it opens
 * the inbox filtered to that session; finished and failed work opens the
 * session itself. Neither ever opens the app's Home screen.
 */
export function notificationPath(payload: NotificationData): string {
  if (payload.kind === "approval") return inboxPath({ machineID: payload.machine_id, sessionID: payload.session_id })
  return sessionPath(payload.machine_id, payload.session_id)
}
