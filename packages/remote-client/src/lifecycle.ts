export * as Lifecycle from "./lifecycle.js"

/**
 * How a client observes foreground and background, injected by the app (`AppState` on native,
 * `visibilitychange` on the web). Network availability is not part of this seam.
 */
export type State = "foreground" | "background"

export interface Adapter {
  /** Reports every transition until the returned function is called. */
  readonly subscribe: (listener: (state: State) => void) => () => void
}

/** A lifecycle that is always in the foreground: tests, and clients that never background. */
export function alwaysForeground(): Adapter {
  return { subscribe: () => () => undefined }
}
