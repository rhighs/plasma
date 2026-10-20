import { useEffect, useRef } from "react"
import { invoke } from "@tauri-apps/api/core"
import { emit, listen, type Event } from "@tauri-apps/api/event"
import { refreshServerHarnessCapabilities } from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import { refreshSupercodeCatalog } from "../../../integrations/harness/providers/supercode/supercodeCatalog"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { loadQuickComposerEnabled } from "../../settings/model/settings"
import { launchReceiver } from "../model/launchDelivery"
import { prepareQuickComposerWhenIdle } from "../model/prepareQuickComposer"
import {
  liveQuickCatalog,
  QUICK_COMPOSER_CATALOG_EVENT,
  QUICK_COMPOSER_CATALOG_REQUEST_EVENT,
  QUICK_COMPOSER_LAUNCH_EVENT,
  quickComposerSupported,
  setQuickComposerShortcut,
  type QuickLaunch,
} from "../model/quickComposer"

const transport = createSupercodeTransport()

/**
 * Claims the global shortcut per the setting, answers the panel's requests for
 * model catalogs, and starts sessions handed to this window. The backend keeps
 * each launch until acceptance is acknowledged; mount, focus, and launch events
 * drain the queue through one serialized receiver.
 */
export function useQuickComposerLaunches(onLaunch: (launch: QuickLaunch, id: string) => Promise<void>) {
  const accepting = useRef(new Map<string, Promise<void>>())
  const accepted = useRef(new Set<string>())
  const onLaunchRef = useRef(onLaunch)
  onLaunchRef.current = onLaunch

  useEffect(() => {
    if (!quickComposerSupported()) return
    const enabled = loadQuickComposerEnabled()
    // Each prepared panel is a resident webview; with the shortcut off it
    // waits for the menu bar to build it on first open instead.
    const stopPreparing = enabled ? prepareQuickComposerWhenIdle() : () => {}
    void setQuickComposerShortcut(enabled).catch(() => undefined)

    let disposed = false
    const receive = launchReceiver({
      take: () => invoke("quick_composer_take"),
      accept: (launch, id) => onLaunchRef.current(launch, id),
      ack: (id) => invoke("quick_composer_ack", { id }),
      disposed: () => disposed,
      accepted: accepted.current,
      accepting: accepting.current,
    })
    const take = () =>
      receive().catch((error) => {
        console.error("Quick session delivery failed; session remains queued:", error)
      })
    const onFocus = () => void take()
    const subscriptions: Array<() => void> = []
    const subscribe = async (event: string, handler: (event: Event<unknown>) => void) => {
      const stop = await listen(event, handler)
      if (disposed) stop()
      else subscriptions.push(stop)
    }
    void Promise.all([
      subscribe(QUICK_COMPOSER_LAUNCH_EVENT, () => void take()),
      subscribe(QUICK_COMPOSER_CATALOG_REQUEST_EVENT, (event) => {
        const directory = typeof event.payload === "string" ? event.payload : undefined
        void refreshServerHarnessCapabilities(transport, directory)
          .then(async () => {
            await refreshSupercodeCatalog(transport, directory)
            if (!disposed) void emit(QUICK_COMPOSER_CATALOG_EVENT, liveQuickCatalog(directory))
          })
          .catch(() => undefined)
      }),
    ])
      .then(() => take())
      .catch(() => undefined)
    window.addEventListener("focus", onFocus)
    return () => {
      disposed = true
      receive.dispose()
      stopPreparing()
      for (const stop of subscriptions) stop()
      window.removeEventListener("focus", onFocus)
    }
  }, [])
}
