import { useEffect, useRef } from "react"
import {
  addNotificationResponseReceivedListener,
  getLastNotificationResponse,
  type NotificationResponse,
} from "expo-notifications"
import { routeFor } from "./routing.js"

/**
 * Notification taps on native. Covers the response that launched a cold start and taps while running.
 * A tap lands on the session, or on the inbox filtered to it for an approval. `index.web.ts` is the browser one.
 */
export function useNotificationRouting(open: (path: string) => void): void {
  const handler = useRef(open)
  handler.current = open

  useEffect(() => {
    const response = getLastNotificationResponse()
    const route = (candidate: NotificationResponse | null) => {
      if (candidate === null) return
      const path = routeFor(candidate.notification.request.content.data)
      if (path !== undefined) handler.current(path)
    }
    route(response)
    const subscription = addNotificationResponseReceivedListener(route)
    return () => subscription.remove()
  }, [])
}
