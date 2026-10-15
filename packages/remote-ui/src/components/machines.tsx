import { Pressable, ScrollView, Text, View } from "react-native"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { useTheme } from "../theme/index.js"
import { epochMillis, relativeTime } from "../data/format.js"

/**
 * Machines are a presence chip, not a screen: the reference products all
 * surface a machine as a per-session marker and none of them has a machines
 * list, so a chip in the session list header carries the same information
 * (which machine, is it reachable) without a route nobody opens.
 */

export function machineStatusLabel(status: RemoteMachine.Status): string {
  if (status === "online") return "online"
  if (status === "offline") return "offline"
  return "unpaired"
}

export function PresenceDot(props: { readonly status: RemoteMachine.Status }) {
  const theme = useTheme()
  const color =
    props.status === "online"
      ? theme.feedback.success.text
      : props.status === "offline"
        ? theme.text.muted
        : theme.feedback.danger.text
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no"
      style={{ backgroundColor: color, borderRadius: theme.radius.pill, height: 8, width: 8 }}
    />
  )
}

export interface MachineChipProps {
  readonly machine: RemoteMachine.Info
  /** Live presence wins over the index's cached status. */
  readonly status: RemoteMachine.Status
  readonly selected?: boolean
  readonly onPress?: () => void
}

export function MachineChip(props: MachineChipProps) {
  const theme = useTheme()
  const body = (
    <View style={{ alignItems: "center", backgroundColor: props.selected === true ? theme.background.raised : theme.background.surface, borderColor: props.selected === true ? theme.border.strong : theme.border.default, borderRadius: theme.radius.pill, borderWidth: 1, flexDirection: "row", gap: theme.space.sm, minHeight: 32, paddingHorizontal: theme.space.md }}>
      <PresenceDot status={props.status} />
      <Text style={{ color: theme.text.primary, fontSize: theme.type.size.sm }} numberOfLines={1}>
        {props.machine.name}
      </Text>
      <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
        {machineStatusLabel(props.status)}
        {props.status === "offline" ? ` · ${relativeTime(epochMillis(props.machine.last_seen))}` : ""}
      </Text>
    </View>
  )
  if (props.onPress === undefined) return body
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={`${props.machine.name}, ${machineStatusLabel(props.status)}`} onPress={props.onPress}>
      {body}
    </Pressable>
  )
}

export interface MachineStripProps {
  readonly machines: ReadonlyArray<RemoteMachine.Info>
  readonly presence: Readonly<Record<string, RemoteMachine.Status>>
  readonly selectedID?: string
  readonly onSelect?: (machineID: string) => void
  readonly onPair?: () => void
}

/** The session list header: every paired machine, its presence, and pairing. */
export function MachineStrip(props: MachineStripProps) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.sm, paddingHorizontal: theme.space.lg, paddingVertical: theme.space.md }}>
      {props.machines.length === 0 ? (
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
          No machines are paired to this account yet.
        </Text>
      ) : (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: theme.space.sm }}>
          {props.machines.map((machine) => (
            <MachineChip
              key={machine.id}
              machine={machine}
              status={props.presence[machine.id] ?? machine.status}
              selected={props.selectedID === machine.id}
              onPress={props.onSelect === undefined ? undefined : () => props.onSelect?.(machine.id)}
            />
          ))}
        </ScrollView>
      )}
      {props.onPair === undefined ? null : (
        <Pressable accessibilityRole="button" onPress={props.onPair}>
          <Text style={{ color: theme.text.link, fontSize: theme.type.size.sm }}>Pair a machine</Text>
        </Pressable>
      )}
    </View>
  )
}
