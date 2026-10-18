import { useState } from "react"
import { Text, View } from "react-native"
import { useRemote } from "../remote/index.js"
import { Button, LoadingState, Note, Screen, TextField } from "../components/index.js"
import { message } from "../data/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Sign-in, the client's entry point: the one screen that has to invite the
 * first action and state what that action grants.
 *
 * The route sits outside the protected group so a deep link into a protected
 * route can be resolved to it instead of being swallowed — which is also why
 * it accepts `next` and hands it back on success. The composition follows the
 * reference's sign-in panel rather than a desktop form page: one centred
 * column, a heading and one sentence of consequence, the fields, the single
 * primary action, and the next step (pairing a machine) stated below it.
 */
export interface SignInScreenProps {
  /** Where to go once signed in, from the link that was being resolved. */
  readonly next?: string
  readonly onSignedIn: (next?: string) => void
}

export function SignInScreen(props: SignInScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const [email, setEmail] = useState("")
  const [password, setPassword] = useState("")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | undefined>(undefined)

  const column = {
    alignSelf: "center" as const,
    gap: theme.space.xl,
    maxWidth: 420,
    padding: theme.space.lg,
    width: "100%" as const,
  }

  if (remote.session.status === "checking") {
    return (
      <Screen title="Supercode Remote">
        <View style={column}>
          <LoadingState label="Checking your session…" />
        </View>
      </Screen>
    )
  }

  const submit = () => {
    setBusy(true)
    setError(undefined)
    remote.signIn(email, password).then(
      () => {
        setBusy(false)
        props.onSignedIn(props.next)
      },
      (failure: unknown) => {
        setBusy(false)
        setError(message(failure))
      },
    )
  }

  return (
    <Screen title="Supercode Remote">
      <View style={column}>
        <View style={{ gap: theme.space.xs }}>
          <Text
            style={{
              color: theme.text.primary,
              fontSize: theme.type.size.heading,
              fontWeight: theme.type.weight.semibold,
            }}
          >
            Sign in
          </Text>
          <Text
            style={{
              color: theme.text.secondary,
              fontSize: theme.type.size.md,
              lineHeight: theme.type.size.md * theme.type.lineHeight.normal,
            }}
          >
            Your machines and their sessions appear here. Sign in with the account the machines are paired to.
          </Text>
        </View>
        <View style={{ gap: theme.space.md }}>
          <TextField
            label="Email"
            value={email}
            onChangeText={setEmail}
            autoCapitalize="none"
            keyboardType="email-address"
            placeholder="you@example.com"
          />
          <TextField label="Password" value={password} onChangeText={setPassword} secure placeholder="Your password" />
          {error === undefined ? null : (
            <Note tone="danger" title="Could not sign in">
              {error}
            </Note>
          )}
          <Button label="Sign in" onPress={submit} busy={busy} disabled={email === "" || password === ""} />
        </View>
        <View
          style={{
            backgroundColor: theme.background.inset,
            borderColor: theme.border.subtle,
            borderRadius: theme.radius.md,
            borderWidth: 1,
            gap: theme.space.sm,
            padding: theme.space.md,
          }}
        >
          <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
            To add a machine, run this on it and approve the code it prints:
          </Text>
          <Text
            selectable
            style={{ color: theme.formfield.text, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}
          >
            supercode remote pair
          </Text>
        </View>
      </View>
    </Screen>
  )
}
