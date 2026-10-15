import { useLocalSearchParams } from "expo-router"
import { DiffScreen } from "@supercode/remote-ui/screens"
import { first, useBack } from "../../../../../../navigation.js"

/**
 * Diff review for a session's last turn range: unified on a phone, split on a
 * wide screen, and stating its range either way.
 */
export default function DiffRoute() {
  const params = useLocalSearchParams<{ machineID: string; sessionID: string }>()
  const machineID = first(params.machineID) ?? ""
  const sessionID = first(params.sessionID) ?? ""
  const back = useBack("/")

  return <DiffScreen machineID={machineID} sessionID={sessionID} onBack={back} />
}
