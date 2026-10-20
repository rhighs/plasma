import { useLocalSearchParams, useRouter } from "expo-router"
import { PairMachineScreen } from "@supercode/remote-ui/screens"
import { first, useBack } from "../../navigation.js"

/** Pairing approval: the machine prints a code, and the user approves it after checking the name and fingerprint. */
export default function PairRoute() {
  const router = useRouter()
  const back = useBack("/")
  const params = useLocalSearchParams<{ code?: string }>()

  return <PairMachineScreen initialCode={first(params.code)} onApproved={() => router.replace("/")} onBack={back} />
}
