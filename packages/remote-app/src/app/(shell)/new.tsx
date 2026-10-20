import { useLocalSearchParams } from "expo-router"
import { NewSessionScreen } from "@supercode/remote-ui/screens"
import { first } from "../../navigation.js"

/** Start a session. `prompt` prefills the first instruction, `machine` preselects where it runs. */
export default function NewSessionRoute() {
  const params = useLocalSearchParams<{ prompt?: string; machine?: string }>()
  return <NewSessionScreen initialPrompt={first(params.prompt)} initialMachineID={first(params.machine)} />
}
