import type { WatchInfo } from "@supercode/client"
import { createStore, produce } from "solid-js/store"

type State = {
  /** Watchers by the session that owns them, newest first. */
  bySession: Record<string, WatchInfo[] | undefined>
}

const [state, setState] = createStore<State>({ bySession: {} })

export const watches = state

/** Every watcher a session owns, running or not; a stopped one keeps its row until it is removed. */
export const watchesFor = (sessionID: string) => state.bySession[sessionID] ?? []

export const liveWatchers = (sessionID: string) =>
  watchesFor(sessionID).filter((watch) => watch.state === "running" || watch.state === "paused")

export const upsertWatch = (watch: WatchInfo) =>
  setState(
    produce((draft) => {
      const list = draft.bySession[watch.sessionID] ?? []
      const index = list.findIndex((entry) => entry.id === watch.id)
      if (index >= 0) list[index] = watch
      else list.unshift(watch)
      draft.bySession[watch.sessionID] = list
    }),
  )
