import { createStore, reconcile } from "solid-js/store"
import type { LocationRef } from "@supercode/client"
import { createSimpleContext } from "./helper"
import type { PromptInfo } from "../prompt/history"
import { useTuiStartup } from "./runtime"

export type HomeRoute = {
  type: "home"
  prompt?: PromptInfo
  // Location carried over from the previous session or project picker so a new session lands there.
  location?: LocationRef
}

export type SessionRoute = {
  type: "session"
  sessionID: string
  prompt?: PromptInfo
}

export type PluginRoute = {
  type: "plugin"
  id: string
  name: string
  data?: Record<string, unknown>
}

export type SettingsRoute = {
  type: "settings"
  focus?: string
  back: HomeRoute | SessionRoute | PluginRoute
}

export type Route = HomeRoute | SessionRoute | PluginRoute | SettingsRoute

export const { use: useRoute, provider: RouteProvider } = createSimpleContext({
  name: "Route",
  init: (props: { initialRoute?: Route }) => {
    const startup = useTuiStartup()
    const [store, setStore] = createStore<Route>(
      props.initialRoute ?? decodeInitialRoute(startup.initialRoute) ?? { type: "home" },
    )

    return {
      get data() {
        return store
      },
      navigate(route: Route) {
        setStore(reconcile(route))
      },
    }
  },
})

export function decodeInitialRoute(value: unknown): Route | undefined {
  if (!value || typeof value !== "object" || !("type" in value)) return
  if (value.type === "home") {
    if (!("location" in value)) return { type: "home" }
    const location = locationRef(value.location)
    return location ? { type: "home", location } : { type: "home" }
  }
  if (value.type === "session" && "sessionID" in value && typeof value.sessionID === "string") {
    return { type: "session", sessionID: value.sessionID }
  }
  if (
    value.type === "plugin" &&
    "id" in value &&
    typeof value.id === "string" &&
    "name" in value &&
    typeof value.name === "string"
  ) {
    const data =
      "data" in value && typeof value.data === "object" && value.data !== null && !Array.isArray(value.data)
        ? (value.data as Record<string, unknown>)
        : undefined
    if (data) return { type: "plugin", id: value.id, name: value.name, data }
    return { type: "plugin", id: value.id, name: value.name }
  }
}

function locationRef(value: unknown): LocationRef | undefined {
  if (!value || typeof value !== "object" || !("directory" in value) || typeof value.directory !== "string") return
  if (!("workspaceID" in value) || value.workspaceID === undefined) return { directory: value.directory }
  if (typeof value.workspaceID !== "string") return
  return { directory: value.directory, workspaceID: value.workspaceID }
}

export function useRouteData<T extends Route["type"]>(type: T) {
  const route = useRoute()
  return route.data as Extract<Route, { type: typeof type }>
}
