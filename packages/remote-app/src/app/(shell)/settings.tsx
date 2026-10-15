import { useRouter } from "expo-router"
import { SettingsScreen } from "@supercode/remote-ui/screens"

export default function SettingsRoute() {
  const router = useRouter()
  return <SettingsScreen onPair={() => router.push("/pair")} />
}
