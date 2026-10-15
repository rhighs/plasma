import { useEffect, useRef } from "react"
import * as Notifications from "expo-notifications"
import { routeFor } from "./routing.js"

/**
 * Notification taps, on the platform that has them.
 *
 * Both entry paths are covered: the response that launched a cold start, and a
 * tap while the app is running. A tap lands on the session — or, for an
 * approval, on the inbox filtered to it — and never on the app's Home screen,
 * which is the failure both reference products shipped.
 *
 * This is the native implementation. `index.web.ts` is the browser one: Expo
 * has no web push, and the web client's inbox is the durable record.
 */
export function useNotificationRouting(open: (path: string) => void): void {
  const handler = useRef(open)
  handler.current = open

  useEffect(() => {
    const response = Notifications.getLastNotificationResponse()
    const route = (candidate: Notifications.NotificationResponse | null) => {
      if (candidate === null) return
      const path = routeFor(candidate.notification.request.content.data)
      if (path !== undefined) handler.current(path)
    }
    route(response)
    const subscription = Notifications.addNotificationResponseReceivedListener(route)
    return () => subscription.remove()
  }, [])
}
