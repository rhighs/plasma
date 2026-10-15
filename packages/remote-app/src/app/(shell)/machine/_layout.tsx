import { Stack } from "expo-router"

/**
 * The session routes. They live inside the shell so the browser keeps its
 * sidebar while a session is open, and they are a nested stack so a phone can
 * push the diff over the session and come back to it.
 */
export default function SessionStackLayout() {
  return <Stack screenOptions={{ headerShown: false }} />
}
