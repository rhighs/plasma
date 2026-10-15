import { useLocalSearchParams, useRouter } from "expo-router"
import { SignInScreen } from "@supercode/remote-ui/screens"
import { first } from "../navigation.js"

/**
 * Sign-in is a route outside the protected group, and it carries `next` — the
 * route the user was trying to reach — back into the app on success. That is
 * what makes an expired session cost a sign-in rather than a lost link.
 */
export default function SignInRoute() {
  const router = useRouter()
  const params = useLocalSearchParams<{ next?: string }>()
  const next = first(params.next)

  return (
    <SignInScreen
      next={next}
      onSignedIn={(target) => {
        // Only an in-app path is followed; anything else lands on the list.
        router.replace(target !== undefined && target.startsWith("/") ? target : "/")
      }}
    />
  )
}
