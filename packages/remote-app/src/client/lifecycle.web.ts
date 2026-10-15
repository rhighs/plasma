import type { Lifecycle } from "@supercode/remote-client"

/**
 * The browser's lifecycle signal: a tab that is hidden has been backgrounded by
 * the user as far as the connection is concerned, and one that becomes visible
 * again is what the foreground threshold is for.
 *
 * This is a platform file, so it is the browser build's implementation; the
 * base `lifecycle.ts` is `AppState` for iOS and Android.
 */
export function createLifecycleAdapter(): Lifecycle.Adapter {
  return {
    subscribe: (listener) => {
      const report = () => listener(document.visibilityState === "hidden" ? "background" : "foreground")
      document.addEventListener("visibilitychange", report)
      return () => document.removeEventListener("visibilitychange", report)
    },
  }
}
