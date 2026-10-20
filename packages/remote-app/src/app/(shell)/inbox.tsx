import { useLocalSearchParams, useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { InboxScreen } from "@supercode/remote-ui/screens"
import { first } from "../../navigation.js"

/**
 * Approvals inbox: the Activity tab on a phone. Approval notifications open it with `?machine=…&session=…`.
 */
export default function InboxRoute() {
  const router = useRouter()
  const params = useLocalSearchParams<{ machine?: string; session?: string }>()

  return (
    <InboxScreen
      machineID={first(params.machine)}
      sessionID={first(params.session)}
      onOpenSession={(machineID, sessionID) => router.push(Paths.sessionPath(machineID, sessionID))}
      onClearFilter={() => router.replace("/inbox")}
      onPair={() => router.push("/pair")}
    />
  )
}
