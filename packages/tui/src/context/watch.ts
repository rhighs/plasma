import type { WatchInfo } from "@supercode/client"
import { createStore, produce } from "solid-js/store"

type State = {
  /** Watchers by the session that owns them, newest first. */
  bySession: Record<string, WatchInfo[] | undefined>
  /** Watchers the server no longer holds after a restart; they are never resurrected. */
  lost: Record<string, true | undefined>
}

const [state, setState] = createStore<State>({ bySession: {}, lost: {} })

export const watches = state

/** Every watcher a session owns, running or not; a stopped one keeps its row until it is removed. */
export const watchesFor = (sessionID: string) => state.bySession[sessionID] ?? []

export const liveWatchers = (sessionID: string) =>
  watchesFor(sessionID).filter(
    (watch) => !state.lost[watch.id] && (watch.state === "running" || watch.state === "paused"),
  )

export const lostWatchers = (sessionID: string) =>
  watchesFor(sessionID).filter((watch) => state.lost[watch.id] && watch.state !== "stopped")

export const watchSessions = () => Object.keys(state.bySession).filter((id) => liveWatchers(id).length > 0)

export const markLostWatchers = (sessionID: string, held: readonly string[]) =>
  setState(
    produce((draft) => {
      for (const watch of draft.bySession[sessionID] ?? []) {
        if (watch.state === "stopped" || held.includes(watch.id)) continue
        draft.lost[watch.id] = true
      }
    }),
  )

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
