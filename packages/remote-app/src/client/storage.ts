import AsyncStorage from "@react-native-async-storage/async-storage"
import type { AnchorStore } from "@supercode/remote-client"

/**
 * Where the replay anchors live on a device: AsyncStorage, which is backed by
 * the platform's own file storage.
 *
 * The map is small (one message id per watched session) and carries no content,
 * so it is not a credential and does not belong in SecureStore. The browser
 * build uses `localStorage` — see `storage.web.ts`.
 */
const key = "supercode.remote.anchors"

export function anchorStorage(): AnchorStore.Storage {
  return {
    read: async () => (await AsyncStorage.getItem(key)) ?? undefined,
    write: async (value) => {
      await AsyncStorage.setItem(key, value)
    },
  }
}
