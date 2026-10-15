import { useLocalSearchParams, useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { SessionScreen } from "@supercode/remote-ui/screens"
import { first, useBack } from "../../../../../../navigation.js"

/**
 * A session, at the URL both clients agree on:
 * `machine/:machineID/session/:sessionID`. A notification tap, a pasted link
 * and a browser refresh all arrive here.
 */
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
