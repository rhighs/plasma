import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react"
import { Platform } from "react-native"
import { AnchorStore, Connection, Http } from "@supercode/remote-client"
import { Provider as RemoteProvider, type Remote, type RemoteAccountState } from "@supercode/remote-ui/remote"
import { RemoteAccount } from "@supercode/schema/remote-account"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { controlPlaneURL } from "./config.js"
import * as credentials from "./credentials.js"
import { createLifecycleAdapter } from "./lifecycle.js"
import { nativeControlPlaneFetch, nativeControlPlaneSocket } from "./origin.js"
import { anchorStorage } from "./storage.js"

/**
 * The app's half of the shared layer.
 *
 * Everything platform-bound lives here and only here: which control plane to
 * talk to, where tokens are kept, how the app observes backgrounding, and where
 * replay anchors persist. The result is handed to the screens as data, so
 * `@supercode/remote-ui` can stay renderable by a different shell the day the
 * web export is not enough.
 *
 * The connection is the shared `Connection` transport: it owns the status
 * vocabulary, the idle watchdog and the foreground threshold, and it rebuilds
 * itself from the lifecycle adapter when the device comes back. This module
 * only decides *when* it may exist (a signed-in account) and what its frames
 * mean for the screens.
 */
export function ClientProvider(props: { readonly children: ReactNode }) {
  const [session, setSession] = useState<RemoteAccountState>({ status: "checking" })
  const [connection, setConnection] = useState<Connection.Connection | undefined>(undefined)
  const [connectionStatus, setConnectionStatus] = useState<Connection.Status>("connecting")
  const [presence, setPresence] = useState<Readonly<Record<string, RemoteMachine.Status>>>({})
  const [reloadToken, setReloadToken] = useState(0)
  const tokens = useRef<RemoteAccount.Tokens | undefined>(undefined)
  const anchors = useMemo(() => AnchorStore.make(anchorStorage()), [])
  const lifecycle = useMemo(() => createLifecycleAdapter(), [])
  const nativeFetch = useMemo(
    () => (Platform.OS === "web" ? undefined : nativeControlPlaneFetch(controlPlaneURL, fetch)),
    [],
  )

  const http = useMemo(
    () =>
      Http.make({
        baseUrl: controlPlaneURL,
        // The browser carries the access token in an httpOnly cookie, so its
        // `token` is deliberately absent and nothing in the page holds it.
        token: () => (credentials.mode === "bearer" ? tokens.current?.access : undefined),
        credentials: credentials.mode === "cookie" ? "include" : undefined,
        fetch: nativeFetch,
      }),
    [nativeFetch],
  )

  const reload = useCallback(() => setReloadToken((value) => value + 1), [])

  // Restore the session once: anchors first, then stored credentials, then one
  // read of the account with a single refresh attempt when the access token has
  // expired. A revoked device ends here as signed-out rather than retrying.
  useEffect(() => {
    let current = true
    void (async () => {
      await anchors.load()
      const stored = await credentials.load()
      tokens.current = stored
      const restored = await restoreSession(http, stored)
      if (!current) return
      setSession(restored)
    })()
    return () => {
      current = false
    }
  }, [anchors, http])

  // One live socket per signed-in session. The transport owns reconnects; the
  // effect's cleanup is what tells it the account went away.
  useEffect(() => {
    if (session.status !== "signed-in") {
      setConnection(undefined)
      return
    }
    const socket = Connection.open({
      url: controlPlaneURL,
      open: Platform.OS === "web" ? undefined : nativeControlPlaneSocket(controlPlaneURL),
      ticket: () => http.client.ticket({ payload: { label: "supercode remote app" } }).then((result) => result.ticket),
      anchors,
      lifecycle,
      onFrame: (frame) => {
        if (frame.t === "presence") setPresence((previous) => ({ ...previous, [frame.machine_id]: frame.status }))
        // A hole in the stream is not a failure to render: it means the index
        // behind the screens is stale, so the next read has to happen.
        if (frame.t === "resync_required") setReloadToken((value) => value + 1)
      },
      onStatus: (status) => setConnectionStatus(status),
      isTerminal: isUnauthorized,
      onTerminal: () => {
        tokens.current = undefined
        void credentials.clear()
        setSession({ status: "signed-out" })
      },
      log: { info: (message, data) => console.log(`[remote] ${message}`, data ?? "") },
    })
    setConnection(socket)
    return () => {
      socket.dispose()
      setConnection(undefined)
    }
  }, [session.status, http, anchors, lifecycle])

  // A return to the foreground reconciles by refetch instead of trusting events
  // that were never delivered while the app was suspended.
  useEffect(
    () =>
      lifecycle.subscribe((state) => {
        if (state === "foreground") setReloadToken((value) => value + 1)
      }),
    [lifecycle],
  )

  const signIn = useCallback(
    async (email: string, password: string) => {
      const result = await http.account.login({
        payload: {
          email: RemoteAccount.Email.make(email),
          password,
          device: { label: `${Platform.OS} app`, platform: Platform.OS },
        },
      })
      tokens.current = result.tokens
      await credentials.save(result.tokens)
      setSession({ status: "signed-in", account: result.account })
    },
    [http],
  )

  const signOut = useCallback(async () => {
    // Revoking the login session is best-effort: a device that cannot reach the
    // control plane still signs out locally rather than appearing stuck.
    await http.account.logout({}).then(
      () => undefined,
      () => undefined,
    )
    tokens.current = undefined
    await credentials.clear()
    setSession({ status: "signed-out" })
  }, [http])

  const value: Remote = useMemo(
    () => ({
      http,
      connection,
      connectionStatus,
      presence,
      session,
      reloadToken,
      reload,
      signIn,
      signOut,
    }),
    [http, connection, connectionStatus, presence, session, reloadToken, reload, signIn, signOut],
  )

  return <RemoteProvider value={value}>{props.children}</RemoteProvider>
}

/** The account read, with one refresh attempt when the access token has expired. */
async function restoreSession(
  http: Http.Client,
  stored: RemoteAccount.Tokens | undefined,
): Promise<RemoteAccountState> {
  // The failure branch keeps its tag, because the difference between an expired
  // token and every other failure is exactly what this function decides on.
  const account = await http.account.me({}).then(
    (value) => ({ ok: true as const, value }),
    (failure: unknown) => ({ ok: false as const, tag: tagOf(failure) }),
  )
  if (account.ok) return { status: "signed-in", account: account.value }
  if (stored === undefined || account.tag !== "UnauthorizedError") return { status: "signed-out" }

  // An explicit outcome rather than a success-or-failure union: the two branches
  // of a promise do not share a discriminant, so narrowing one out of the union
  // is not something the compiler can do for us.
  const refreshed = await http.account.refresh({ payload: { refresh: stored.refresh } }).then(
    (value) => ({ ok: true as const, value }),
    () => ({ ok: false as const }),
  )
  if (!refreshed.ok) return { status: "signed-out" }
  await credentials.save(refreshed.value.tokens)
  const retry = await http.account.me({}).then(
    (value) => value,
    () => undefined,
  )
  return retry === undefined ? { status: "signed-out" } : { status: "signed-in", account: retry }
}

/** The tagged error's discriminator, without assuming the shape of a success. */
function tagOf(value: unknown): string | undefined {
  if (typeof value !== "object" || value === null || !("_tag" in value)) return undefined
  const tag = value._tag
  return typeof tag === "string" ? tag : undefined
}

function isUnauthorized(value: unknown) {
  return tagOf(value) === "UnauthorizedError"
}
