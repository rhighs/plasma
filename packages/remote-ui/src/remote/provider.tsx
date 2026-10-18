import { createContext, useContext, type ReactNode } from "react"
import type { Connection, Http } from "@supercode/remote-client"
import type { RemoteAccount } from "@supercode/schema/remote-account"
import type { RemoteMachine } from "@supercode/schema/remote-machine"

/**
 * What a screen may know about the remote product, injected by the app.
 *
 * The app owns everything platform-bound — where tokens live, how the app
 * observes backgrounding, which control plane it talks to — and hands the
 * result here as data. Screens therefore read connection state, presence and
 * the account without importing Expo, a DOM API or a router, which is what
 * keeps this package renderable by a web shell, a native shell, or a test.
 */
export interface RemoteAccountState {
  readonly status: "checking" | "signed-in" | "signed-out"
  readonly account?: RemoteAccount.Info
}

export interface Remote {
  /** The typed control-plane client. Every read goes through it. */
  readonly http: Http.Client
  /** The live socket. Absent while signed out, or before one is opened. */
  readonly connection?: Connection.Connection
  readonly connectionStatus: Connection.Status
  /**
   * Live machine connectivity from presence frames. It outranks the status in
   * the machine index, which is a cache from the last snapshot.
   */
  readonly presence: Readonly<Record<string, RemoteMachine.Status>>
  readonly session: RemoteAccountState
  /** Changes when the app returns to the foreground or a resync is required. */
  readonly reloadToken: number
  readonly reload: () => void
  readonly signIn: (email: string, password: string) => Promise<void>
  readonly signOut: () => Promise<void>
}

const context = createContext<Remote | undefined>(undefined)

export function Provider(props: { readonly value: Remote; readonly children: ReactNode }) {
  return <context.Provider value={props.value}>{props.children}</context.Provider>
}

export function useRemote(): Remote {
  const value = useContext(context)
  if (value === undefined) throw new Error("Screens must render inside the remote provider")
  return value
}

/** The machine's status with live presence applied over the cached index value. */
export function statusOf(
  remote: Remote,
  machine: { readonly id: string; readonly status: RemoteMachine.Status },
): RemoteMachine.Status {
  return remote.presence[machine.id] ?? machine.status
}
