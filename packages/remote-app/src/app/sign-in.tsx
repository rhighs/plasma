import { useLocalSearchParams, useRouter } from "expo-router"
import { SignInScreen } from "@supercode/remote-ui/screens"
import { first } from "../navigation.js"

/** Sign-in carries `next` back into the app on success, so an expired session costs a sign-in, not the link. */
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
