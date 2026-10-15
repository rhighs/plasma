export * as Lifecycle from "./lifecycle.js"

/**
 * How a client observes its app moving between the foreground and the
 * background, injected rather than imported.
 *
 * `AppState` on native and `visibilitychange` on the web are the two real
 * implementations, and both live in the app packages. Nothing in this package
 * may reach a platform API, so the seam is the only way the reconnect
 * transport learns that a device was suspended — and it is what makes the
 * transport testable without a device.
 *
 * Network availability is deliberately not part of this seam. A platform
 * network monitor (`NetInfo` on native, the `online` event on the web) already
 * has to feed the query layer's `onlineManager`, which refetches; the transport
 * exposes `resync` for the case where the socket itself needs replacing.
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
