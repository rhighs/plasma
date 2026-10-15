import { useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { SessionListScreen } from "@supercode/remote-ui/screens"

/**
 * Home on a phone: every paired machine and its sessions, grouped by what needs
 * attention and then by recency. On the browser the same list is the sidebar
 * and this route is `index.web.tsx`, because the browser has room for it beside
 * the thing it opens.
 */
export default function SessionsRoute() {
  const router = useRouter()
  return (
    <SessionListScreen
      onOpenSession={(machineID, sessionID) => router.push(Paths.sessionPath(machineID, sessionID))}
      onPair={() => router.push("/pair")}
      onNewSession={() => router.push("/new")}
    />
  )
}
