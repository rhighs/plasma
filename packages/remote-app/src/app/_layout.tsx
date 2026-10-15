import { useEffect } from "react"
import { Stack, usePathname, useRouter } from "expo-router"
import { StatusBar } from "expo-status-bar"
import { Theme } from "@supercode/remote-ui"
import { ClientProvider, useRemote } from "../client/index.js"
import { useNotificationRouting } from "../notifications/index.js"

/**
 * The root layout: one connection, one theme, and the two route groups.
 *
 * `Stack.Protected` is the guard — the sign-in route deliberately sits outside
 * the protected group, so a deep link into a protected route is *resolved*
 * (to sign-in, carrying the link) rather than swallowed by a redirect to Home.
 */
export default function RootLayout() {
  return (
    <ClientProvider>
      <Theme.Provider>
        <RootNavigator />
      </Theme.Provider>
    </ClientProvider>
  )
}

function RootNavigator() {
  const remote = useRemote()
  const router = useRouter()
  const pathname = usePathname()
  const signedIn = remote.session.status === "signed-in"

  // A notification tap while the app is running, or the response that launched
  // it, opens its session — never the app's Home screen.
  useNotificationRouting((path) => router.push(path))

  useEffect(() => {
    if (signedIn || pathname.startsWith("/sign-in")) return
    router.replace({ pathname: "/sign-in", params: { next: pathname } })
  }, [signedIn, pathname, router])

  return (
    <>
      <StatusBar style="auto" />
      <Stack screenOptions={{ headerShown: false }}>
        <Stack.Protected guard={signedIn}>
          <Stack.Screen name="(shell)" />
        </Stack.Protected>
        <Stack.Protected guard={!signedIn}>
          <Stack.Screen name="sign-in" />
        </Stack.Protected>
      </Stack>
    </>
  )
}
