import type { AnchorStore } from "@supercode/remote-client"

/**
 * The browser's replay anchors: `localStorage`, which is synchronous and
 * survives a refresh. Nothing sensitive is stored — an anchor is the id of the
 * last message the client already holds, and the transcript itself is re-read
 * from the machine.
 *
 * This is a platform file; the base `storage.ts` uses AsyncStorage on native.
 */
const key = "supercode.remote.anchors"

export function anchorStorage(): AnchorStore.Storage {
  return {
    read: async () => window.localStorage.getItem(key) ?? undefined,
    write: async (value) => {
      window.localStorage.setItem(key, value)
    },
  }
}
