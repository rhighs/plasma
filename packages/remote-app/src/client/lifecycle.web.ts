import type { Lifecycle } from "@supercode/remote-client"

/** A hidden tab counts as backgrounded. */
export function createLifecycleAdapter(): Lifecycle.Adapter {
  return {
    subscribe: (listener) => {
      const report = () => listener(document.visibilityState === "hidden" ? "background" : "foreground")
      document.addEventListener("visibilitychange", report)
      return () => document.removeEventListener("visibilitychange", report)
    },
  }
}
