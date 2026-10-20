import { AppState } from "react-native"
import type { Lifecycle } from "@supercode/remote-client"

/**
 * Only `background` counts as leaving. `inactive` (app switcher, incoming call) is a transition, not a suspension.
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
