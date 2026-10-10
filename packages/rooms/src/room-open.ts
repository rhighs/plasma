import { ROOMS_REF } from "./room.js"

/**
 * The room a creation event should open, when it belongs to the tree the user is viewing.
 * Rooms are recognized by the plugin-owned `ruleRef`, never by a core channel rule.
 */
export function roomToOpen(
  event: { readonly channel: { readonly id: string; readonly rootID: string; readonly ruleRef?: string } },
  route: { readonly type: string; readonly sessionID?: string },
  root: (sessionID: string) => string,
): { readonly sessionID: string; readonly channelID: string } | undefined {
  if (event.channel.ruleRef !== ROOMS_REF) return undefined
  if (route.type !== "session" || route.sessionID === undefined) return undefined
  if (root(route.sessionID) !== event.channel.rootID) return undefined
  return { sessionID: event.channel.rootID, channelID: event.channel.id }
}
