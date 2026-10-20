import { Text, View } from "react-native"
import { useRouter } from "expo-router"
import { Theme } from "@supercode/remote-ui"
import { Button, EmptyState } from "@supercode/remote-ui/components"
import { useMachines } from "@supercode/remote-ui/data"

/** Browser main pane before a session is chosen. The sidebar already lists sessions, so this pane only offers pairing and new sessions. */
export default function WebHomeRoute() {
  const theme = Theme.useTheme()
  const router = useRouter()
  const machines = useMachines()

  return (
    <View style={{ backgroundColor: theme.background.canvas, flex: 1, gap: theme.space.lg, padding: theme.space.xl }}>
      <View style={{ gap: theme.space.xs }}>
        <Text
          style={{ color: theme.text.primary, fontSize: theme.type.size.xl, fontWeight: theme.type.weight.semibold }}
        >
          Pick a session
        </Text>
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.md }}>
          Sessions open here with their transcript, live status and approvals.
        </Text>
      </View>

      {(machines.data ?? []).length === 0 ? (
        <EmptyState
          title="No machines paired yet"
          body="Run `supercode remote pair` on a machine, then approve the code it prints. The machine dials out, so no inbound port is needed."
          action={{ label: "Pair a machine", onPress: () => router.push("/pair") }}
        />
      ) : (
        <View style={{ flexDirection: "row", gap: theme.space.md }}>
          <Button label="New session" onPress={() => router.push("/new")} />
          <Button label="Approvals inbox" tone="secondary" onPress={() => router.push("/inbox")} />
        </View>
      )}
    </View>
  )
}
