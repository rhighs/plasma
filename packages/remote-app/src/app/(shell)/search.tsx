import { useRouter } from "expo-router"
import { Paths } from "@supercode/remote-ui"
import { SearchScreen } from "@supercode/remote-ui/screens"

export default function SearchRoute() {
  const router = useRouter()
  return <SearchScreen onOpenSession={(machineID, sessionID) => router.push(Paths.sessionPath(machineID, sessionID))} />
}
