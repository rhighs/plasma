import { useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { SessionListScreen } from "@supercode/remote-ui/screens"

/**
 * Home on a phone: paired machines and their sessions. The browser uses `index.web.tsx` instead, since its sidebar already lists them.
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
