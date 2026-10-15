import { useCallback, useEffect, useState } from "react"

/**
 * The smallest useful async read: a status, the value, and a way to ask again.
 *
 * Deliberately not a cache. The screens in this scaffold read small,
 * server-owned lists; the query layer that will hold transcripts and reconcile
 * after a suspension is a later unit, and inventing half of it here would give
 * that unit something to dismantle first.
 *
 * A reload keeps the last value on screen and re-reads behind it, so a
 * foreground return or a resync never blanks a list the user is reading.
 */
export interface Async<A> {
  readonly status: "loading" | "ready" | "error"
  readonly data?: A
  readonly error?: string
  readonly reload: () => void
}

export function useAsync<A>(load: () => Promise<A>, deps: ReadonlyArray<unknown>): Async<A> {
  const [state, setState] = useState<Omit<Async<A>, "reload">>({ status: "loading" })
  const [nonce, setNonce] = useState(0)

  useEffect(() => {
    let current = true
    load().then(
      (data) => {
        if (current) setState({ status: "ready", data })
      },
      (error: unknown) => {
        if (current) setState((previous) => ({ status: "error", data: previous.data, error: message(error) }))
      },
    )
    return () => {
      current = false
    }
    // `deps` is the caller's dependency list; `nonce` is this hook's own.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, nonce])

  const reload = useCallback(() => {
    setState((previous) => (previous.status === "ready" ? previous : { status: "loading" }))
    setNonce((value) => value + 1)
  }, [])

  return { ...state, reload }
}

/** The contract's errors are tagged classes with a readable message. */
export function message(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === "string") return error
  return "Something went wrong"
}
