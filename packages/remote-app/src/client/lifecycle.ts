import { AppState } from "react-native"
import type { Lifecycle } from "@supercode/remote-client"

/**
 * How the mobile app reports foreground and background.
 *
 * The operating system suspends a backgrounded app's sockets and may never
 * report the network hang, so the transport closes deliberately on the way out
 * and rebuilds on the way back. `inactive` is a transition — the app switcher,
 * an incoming call, the notification shade — not a suspension, so only
 * `background` counts as leaving.
 *
 * The browser build uses `visibilitychange` — see `lifecycle.web.ts`.
 */
export function createLifecycleAdapter(): Lifecycle.Adapter {
  return {
    subscribe: (listener) => {
      const subscription = AppState.addEventListener("change", (state) => {
        listener(state === "background" ? "background" : "foreground")
      })
      return () => subscription.remove()
    },
  }
}
