import type { RemoteFrame } from "@supercode/schema/remote-frame"
import type { RemoteMachine } from "@supercode/schema/remote-machine"

/** A machine and the sessions the control plane's index holds for it. */
export interface MachineSessions {
  readonly machine: RemoteMachine.Info
  readonly revision: number
  readonly sessions: ReadonlyArray<RemoteFrame.Session>
}

/** One session with the machine it runs on, which is what a row has to show. */
export interface SessionEntry {
  readonly machineID: string
  readonly machineName: string
  readonly machineStatus: RemoteMachine.Status
  readonly session: RemoteFrame.Session
}

export interface SessionGroups {
  /** Failed work, and later the sessions holding a pending approval. */
  readonly needsAttention: ReadonlyArray<SessionEntry>
  readonly running: ReadonlyArray<SessionEntry>
  readonly recent: ReadonlyArray<SessionEntry>
}

/**
 * The session list's grouping, computed from what the index actually carries.
 *
 * The control plane's index has `status` and `outcome` and nothing else — it is
 * a cache of the machine's snapshot, not a projection of live execution — so
 * "needs attention" is a failed outcome today. Pending approvals join this group
 * when the approvals feed lands; a session that is merely running is listed
 * under its own heading rather than described as needing a human.
 */
export function groupSessions(entries: ReadonlyArray<SessionEntry>): SessionGroups {
  const byRecency = (a: SessionEntry, b: SessionEntry) => b.session.last_activity_at - a.session.last_activity_at
  const needsAttention: SessionEntry[] = []
  const running: SessionEntry[] = []
  const recent: SessionEntry[] = []

  for (const entry of entries) {
    if (entry.session.status === "running") running.push(entry)
    else if (entry.session.outcome === "failed") needsAttention.push(entry)
    else recent.push(entry)
  }

  return {
    needsAttention: needsAttention.sort(byRecency),
    running: running.sort(byRecency),
    recent: recent.sort(byRecency),
  }
}

export function entriesOf(machines: ReadonlyArray<MachineSessions>): ReadonlyArray<SessionEntry> {
  return machines.flatMap((machine) =>
    machine.sessions.map((session) => ({
      machineID: machine.machine.id,
      machineName: machine.machine.name,
      machineStatus: machine.machine.status,
      session,
    })),
  )
}

/** Filter a machine's or session's worth of entries, for the inbox's query parameters. */
export function filterEntries(
  entries: ReadonlyArray<SessionEntry>,
  filter: { readonly machineID?: string; readonly sessionID?: string },
): ReadonlyArray<SessionEntry> {
  return entries.filter(
    (entry) =>
      (filter.machineID === undefined || entry.machineID === filter.machineID) &&
      (filter.sessionID === undefined || entry.session.session_id === filter.sessionID),
  )
}
