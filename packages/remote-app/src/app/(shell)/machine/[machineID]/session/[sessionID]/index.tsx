import { useLocalSearchParams, useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { SessionScreen } from "@supercode/remote-ui/screens"
import { first, useBack } from "../../../../../../navigation.js"

/** Session route `machine/:machineID/session/:sessionID`. Notification taps, pasted links and refreshes all land here. */
export default function SessionRoute() {
  const router = useRouter()
  const back = useBack("/")
  const params = useLocalSearchParams<{ machineID: string; sessionID: string }>()
  const machineID = first(params.machineID) ?? ""
  const sessionID = first(params.sessionID) ?? ""

  return (
    <SessionScreen
      machineID={machineID}
      sessionID={sessionID}
      onOpenDiff={() => router.push(Paths.diffPath(machineID, sessionID))}
      onBack={back}
    />
  )
}
