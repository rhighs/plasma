import { useState } from "react"
import { View } from "react-native"
import { useRemote } from "../remote/index.js"
import { Button, LoadingState, Note, Screen, TextField } from "../components/index.js"
import { message } from "../data/index.js"

/**
 * Sign-in. The route sits outside the protected group so a deep link into a
 * protected route can be resolved to it instead of being swallowed — which is
 * also why it accepts `next` and hands it back on success.
 */
export interface SignInScreenProps {
  /** Where to go once signed in, from the link that was being resolved. */
  readonly next?: string
  readonly onSignedIn: (next?: string) => void
}

export function SignInScreen(props: SignInScreenProps) {
  const remote = useRemote()
  const [email, setEmail] = useState("")
  const [password, setPassword] = useState("")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | undefined>(undefined)

  if (remote.session.status === "checking") {
    return (
      <Screen title="Supercode Remote">
        <LoadingState label="Checking your session…" />
      </Screen>
    )
  }

  const submit = () => {
    setBusy(true)
    setError(undefined)
    remote.signIn(email, password).then(
      () => setBusy(false),
      (failure: unknown) => {
        setBusy(false)
        setError(message(failure))
      },
    )
  }

  return (
    <Screen title="Supercode Remote" subtitle="Sign in to see the machines paired to your account.">
      <View style={{ gap: 16, padding: 16 }}>
        <TextField
          label="Email"
          value={email}
          onChangeText={setEmail}
          autoCapitalize="none"
          keyboardType="email-address"
          placeholder="you@example.com"
        />
        <TextField label="Password" value={password} onChangeText={setPassword} secure placeholder="Your password" />
        {error === undefined ? null : <Note tone="danger" title="Could not sign in">{error}</Note>}
        <Button label="Sign in" onPress={submit} busy={busy} disabled={email === "" || password === ""} />
      </View>
    </Screen>
  )
}
