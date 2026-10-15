import { useLocalSearchParams, useRouter } from "expo-router"
import { PairMachineScreen } from "@supercode/remote-ui/screens"
import { first, useBack } from "../../navigation.js"

/**
 * Pairing approval. Reached from the session list header, from Settings, and
 * from the empty state a fresh account sees; a machine prints the code and the
 * user approves it here after checking the name and fingerprint.
 */
export default function PairRoute() {
  const router = useRouter()
  const back = useBack("/")
  const params = useLocalSearchParams<{ code?: string }>()

  return (
    <PairMachineScreen
      initialCode={first(params.code)}
      onApproved={() => router.replace("/")}
      onBack={back}
    />
  )
}
