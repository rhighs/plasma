import { Stack } from "expo-router"

/** Session routes, nested in the shell so the browser keeps its sidebar. A phone pushes the diff over the session. */
export default function SessionStackLayout() {
  return <Stack screenOptions={{ headerShown: false }} />
}
