import { useEffect } from "react"
import type { RemoteAccount } from "@supercode/schema/remote-account"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { useRemote } from "../remote/index.js"
import { useAsync, type Async } from "./use-async.js"
import type { MachineSessions } from "./sessions.js"

export { epochMillis, relativeTime, sessionTitle, utcDateTime } from "./format.js"
export {
  entriesOf,
  filterEntries,
  groupSessions,
  type MachineSessions,
  type SessionEntry,
  type SessionGroups,
} from "./sessions.js"
export { message, useAsync, type Async } from "./use-async.js"

/**
 * Reads that every screen shares.
 *
 * Each one folds `reloadToken` into its dependencies, so a foreground return or
 * a `resync_required` frame re-reads the index behind the screen instead of
 * leaving it showing a snapshot the user has no reason to distrust.
 *
 * Machine and session identifiers arrive from URLs, so they are strings; the
 * brand constructor at each call marks the URL-to-brand boundary, and the
 * control plane rejects a value that is not one of its ids rather than the app
 * guessing.
 */

export function useMachines(): Async<ReadonlyArray<RemoteMachine.Info>> {
  const remote = useRemote()
  return useAsync(() => remote.http.machines.list({}).then((result) => result.data), [remote, remote.reloadToken])
}

export function useMachineSessions(): Async<ReadonlyArray<MachineSessions>> {
  const remote = useRemote()
  return useAsync(async () => {
    const machines = (await remote.http.machines.list({})).data
    const lists = await Promise.all(
      machines.map(async (machine) => {
        // One unreachable machine must not blank the list for the others; a
        // machine with nothing to show is reported by its own status instead.
        const list = await remote.http.machines.sessions({ params: { id: machine.id }, query: {} }).then(
          (value) => value,
          () => undefined,
        )
        if (list === undefined) return undefined
        return { machine, revision: list.revision, sessions: list.data } satisfies MachineSessions
      }),
    )
    return lists.filter((list) => list !== undefined)
  }, [remote, remote.reloadToken])
}

export function useWorkspaces(machineID: string | undefined): Async<ReadonlyArray<RemoteFrame.Workspace>> {
  const remote = useRemote()
  return useAsync(
    () =>
      machineID === undefined
        ? Promise.resolve([])
        : remote.http.machines
            .workspaces({ params: { id: RemoteMachine.ID.make(machineID) } })
            .then((result) => result.data),
    [remote, machineID, remote.reloadToken],
  )
}

export function useLoginSessions(): Async<ReadonlyArray<RemoteAccount.LoginSessionInfo>> {
  const remote = useRemote()
  return useAsync(
    () => remote.http.account.sessions.list({}).then((result) => result.data),
    [remote, remote.reloadToken],
  )
}

/**
 * Keeps a machine's or a session's stream subscribed while a screen is mounted.
 *
 * The connection replays every subscription it holds on reconnect, so a screen
 * only has to state what it is watching once; the transport owns the rest.
 */
export function useSubscription(machineID: string | undefined, sessionID?: string): void {
  const remote = useRemote()
  const connection = remote.connection
  useEffect(() => {
    if (machineID === undefined || connection === undefined) return
    connection.subscribe(machineID, sessionID)
    return () => connection.unsubscribe(machineID, sessionID)
  }, [connection, machineID, sessionID])
}
