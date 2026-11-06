import { useCallback, useEffect, useState } from "react"

/**
 * A status, the value, and a way to ask again. Not a cache. A reload keeps the
 * last value on screen, so a foreground return or a resync never blanks a list.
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
