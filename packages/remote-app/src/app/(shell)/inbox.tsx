import { useLocalSearchParams, useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { InboxScreen } from "@supercode/remote-ui/screens"
import { first } from "../../navigation.js"

/**
 * The durable inbox: the Activity tab on a phone, the approvals surface on the
 * web, and the destination of an approval notification — which arrives as
 * `?machine=…&session=…` rather than as a link to Home.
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
