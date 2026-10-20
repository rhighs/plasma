/**
 * The browser has no Expo push, so there are no taps to route. The web inbox is the durable record,
 * and the same route shapes stay reachable by URL.
 */
export function useNotificationRouting(_open: (path: string) => void): void {
  return undefined
}
