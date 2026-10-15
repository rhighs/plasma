import { Text, View } from "react-native"
import { Button, Note, Screen } from "../components/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Diff review for the session's last turn range.
 *
 * The phone is a review-and-steer surface and the browser is where deep reading
 * happens, so this route states its range and renders unified on a phone and
 * split on a wide screen. Until the machine's connector serves the relayed
 * `session.diff` method there is nothing to render, and saying so is the honest
 * state — an empty pane would read as "no changes were made".
 */
export interface DiffScreenProps {
  readonly machineID: string
  readonly sessionID: string
  readonly onBack?: () => void
}

export function DiffScreen(props: DiffScreenProps) {
  const theme = useTheme()
  return (
    <Screen
      title="Changes"
      subtitle={`${props.sessionID} · since this session's last turn`}
      header={props.onBack === undefined ? undefined : <Button label="Back to session" tone="quiet" onPress={props.onBack} />}
    >
      <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
        <Note tone="warning" title="This machine does not serve diffs yet">
          Review needs the machine's connector to accept the `session.diff` relay method, which it does not do yet. The
          range this view reports is already fixed — the session's last turn — so what is missing is only the machine's
          half.
        </Note>
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          When it lands: per-file add and remove counts, a unified patch on a phone and split on a wide screen, comments
          collected before submission, and a stated file cap for very large changes.
        </Text>
      </View>
    </Screen>
  )
}
