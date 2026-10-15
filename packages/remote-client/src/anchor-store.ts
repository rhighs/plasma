export * as AnchorStore from "./anchor-store.js"

/**
 * The last message id the client holds for each session it watches.
 *
 * Reconnect resumes forward from this anchor rather than replaying the whole
 * transcript, so it is read on every subscribe and written as messages are
 * applied. The map itself is small and JSON-shaped; persistence is the only
 * platform-bound part and is injected, because `localStorage`, `AsyncStorage`
 * and a SecureStore are all different and none of them belongs here.
 */
export interface Storage {
  /** The persisted map, or undefined when nothing has been stored yet. */
  readonly read: () => Promise<string | undefined>
  /** Persists the whole map. */
  readonly write: (value: string) => Promise<void>
}

/** The read side of the store: what the reconnect transport needs. */
export interface Anchors {
  readonly get: (machineID: string, sessionID: string) => string | undefined
}

export interface Store extends Anchors {
  /**
   * Records the last message the client holds and persists the map. Called once
   * per applied message, so a storage implementation that persists slowly is
   * where coalescing belongs, not here.
   */
  readonly record: (machineID: string, sessionID: string, messageID: string) => Promise<void>
  readonly forget: (machineID: string, sessionID: string) => Promise<void>
  /**
   * Keeps only the anchors for sessions a machine still lists. Called with the
   * machine's session list so an anchor for a deleted session does not sit
   * around forever and get replayed into a 404.
   */
  readonly retain: (machineID: string, sessionIDs: ReadonlyArray<string>) => Promise<void>
  /** Hydrates from storage. Runs once, before the first connect. */
  readonly load: () => Promise<void>
}

export function sessionKey(machineID: string, sessionID: string): string {
  return `${machineID}/${sessionID}`
}

export function memory(initial?: string): Storage {
  let value = initial
  return {
    read: async () => value,
    write: async (next) => {
      value = next
    },
  }
}

export function make(storage: Storage = memory()): Store {
  const anchors = new Map<string, string>()
  // Writes are serialized: two anchors recorded in the same tick must not land
  // out of order, and an older snapshot must never overwrite a newer one. A
  // failed write is reported to the caller and does not cancel the next one.
  let writes: Promise<void> = Promise.resolve()

  const persist = () => {
    const value = JSON.stringify(Object.fromEntries(anchors))
    writes = writes.then(
      () => storage.write(value),
      () => storage.write(value),
    )
    return writes
  }

  return {
    get: (machineID, sessionID) => anchors.get(sessionKey(machineID, sessionID)),
    record: (machineID, sessionID, messageID) => {
      anchors.set(sessionKey(machineID, sessionID), messageID)
      return persist()
    },
    forget: (machineID, sessionID) => {
      anchors.delete(sessionKey(machineID, sessionID))
      return persist()
    },
    retain: (machineID, sessionIDs) => {
      const keep = new Set(sessionIDs.map((sessionID) => sessionKey(machineID, sessionID)))
      const prefix = `${machineID}/`
      for (const key of anchors.keys()) if (key.startsWith(prefix) && !keep.has(key)) anchors.delete(key)
      return persist()
    },
    load: async () => {
      const value = await storage.read()
      if (value === undefined) return
      let parsed: unknown
      try {
        parsed = JSON.parse(value)
      } catch {
        // A corrupt map costs a refetch from the start of the transcript; it
        // never fabricates an anchor that the machine cannot serve.
        return
      }
      if (typeof parsed !== "object" || parsed === null) return
      for (const [key, messageID] of Object.entries(parsed)) {
        if (typeof messageID === "string") anchors.set(key, messageID)
      }
    },
  }
}
