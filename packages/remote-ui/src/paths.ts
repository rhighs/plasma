/** URL vocabulary shared by the web and mobile clients. Deriving paths here keeps links and notifications in agreement. */

export function sessionPath(machineID: string, sessionID: string): string {
  return `/machine/${encodeURIComponent(machineID)}/session/${encodeURIComponent(sessionID)}`
}

export function diffPath(machineID: string, sessionID: string): string {
  return `${sessionPath(machineID, sessionID)}/diff`
}

/** The inbox, optionally filtered to one machine and session. A notification carries only its ids. */
export function inboxPath(filter: { readonly machineID?: string; readonly sessionID?: string } = {}): string {
  const query = new URLSearchParams()
  if (filter.machineID !== undefined) query.set("machine", filter.machineID)
  if (filter.sessionID !== undefined) query.set("session", filter.sessionID)
  const suffix = query.toString()
  return suffix === "" ? "/inbox" : `/inbox?${suffix}`
}

/** Notification triggers. */
type NotificationKind = "approval" | "finished" | "failed"

interface NotificationData {
  readonly machine_id: string
  readonly session_id: string
  readonly kind: NotificationKind
}

/** An approval opens the inbox filtered to its session so it can be answered; finished and failed work open the session. */
export function notificationPath(payload: NotificationData): string {
  if (payload.kind === "approval") return inboxPath({ machineID: payload.machine_id, sessionID: payload.session_id })
  return sessionPath(payload.machine_id, payload.session_id)
}
