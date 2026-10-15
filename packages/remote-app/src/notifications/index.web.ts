/**
 * The browser has no Expo push: `expo-notifications` supports Android and iOS
 * only, and the product plan defers Web Push. The web client's inbox is the
 * durable record, so there is nothing to route here — the same route shapes are
 * still reachable by URL, which is what a web notification will use when it
 * lands.
 */
export function useNotificationRouting(_open: (path: string) => void): void {
  return undefined
}
