import { Pressable, Text, View } from "react-native"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { useTheme, type Theme } from "../theme/index.js"
import { Button, Divider } from "./primitives.js"
import { epochMillis, relativeTime } from "../data/format.js"

/**
 * The machine list: the things this account owns, and the state each one is in.
 *
 * This is our project list. The reference's rail is a vertical list — a label
 * with one add affordance above project rows that carry their name, their
 * detail line and their state — and its machines list repeats the shape under
 * each machine's own name ("Offline · reconnect to check access"). A
 * horizontal strip of chips, which is what this used to be, hides the third
 * machine off-screen on a phone and leaves no line for the host or the last
 * contact; a row has room for both. `MachineChip` stays for a caller that
 * wants the same facts on one line.
 */

export function machineStatusLabel(status: RemoteMachine.Status): string {
  if (status === "online") return "online"
  if (status === "offline") return "offline"
  return "unpaired"
}

/**
 * The status line a machine row states: which state, and — only while the
 * machine is absent — when it was last seen. A live machine is not dated,
 * because its last contact is now; a machine that has never reported is said
 * so rather than dated to "never".
 */
export function machineStatusLine(status: RemoteMachine.Status, lastSeen?: number, now: number = Date.now()): string {
  if (status === "online") return "online"
  if (status !== "offline") return "unpaired"
  return lastSeen === undefined ? "offline · never seen" : `offline · last seen ${relativeTime(lastSeen, now)}`
}

/**
 * The colour a machine state paints its dot and its label with.
 *
 * The status vocabulary is the theme's own word for this ("what a machine or
 * session row paints its dot and label with"): a reachable machine is the
 * emerald the reference reserves for a good state, an absent one is the idle
 * grey it paints content at 45-55% with, and a revoked key is the refusal role
 * — present, but no longer allowed to act.
 */
export function presenceColor(theme: Theme, status: RemoteMachine.Status): string {
  if (status === "online") return theme.status.done
  if (status === "offline") return theme.status.idle
  return theme.status.refused
}

export function PresenceDot(props: { readonly status: RemoteMachine.Status }) {
  const theme = useTheme()
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no"
      style={{
        backgroundColor: presenceColor(theme, props.status),
        borderRadius: theme.radius.pill,
        height: 8,
        width: 8,
      }}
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

/** The compact form of a machine row: dot, name, state, all on one line. */
export function MachineChip(props: MachineChipProps) {
  const theme = useTheme()
  const statusLine = machineStatusLine(props.status, epochMillis(props.machine.last_seen))
  const body = (
    <View
      style={{
        alignItems: "center",
        backgroundColor: props.selected === true ? theme.background.raised : theme.background.surface,
        borderColor: props.selected === true ? theme.border.strong : theme.border.default,
        borderRadius: theme.radius.pill,
        borderWidth: 1,
        flexDirection: "row",
        gap: theme.space.sm,
        minHeight: 32,
        paddingHorizontal: theme.space.md,
      }}
    >
      <PresenceDot status={props.status} />
      <Text style={{ color: theme.text.primary, fontSize: theme.type.size.sm }} numberOfLines={1}>
        {props.machine.name}
      </Text>
      <Text style={{ color: presenceColor(theme, props.status), fontSize: theme.type.size.xs }}>{statusLine}</Text>
    </View>
  )
  if (props.onPress === undefined) return body
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${props.machine.name}, ${statusLine}`}
      accessibilityState={{ selected: props.selected === true }}
      onPress={props.onPress}
    >
      {body}
    </Pressable>
  )
}

function MachineRow(props: {
  readonly machine: RemoteMachine.Info
  readonly status: RemoteMachine.Status
  readonly selected: boolean
  readonly onPress?: () => void
}) {
  const theme = useTheme()
  const statusLine = machineStatusLine(props.status, epochMillis(props.machine.last_seen))
  const statusColor = presenceColor(theme, props.status)
  const host = [props.machine.hostname, props.machine.os, props.machine.arch]
    .filter((part) => part !== undefined)
    .join(" · ")
  // The detail line falls back to the pairing age, so a row that has never
  // reported a host still says something it knows rather than nothing.
  const detail = host === "" ? `paired ${relativeTime(epochMillis(props.machine.created))}` : host
  const fill = (pressed: boolean) =>
    props.selected ? theme.selection.default : pressed ? theme.selection.hover : "transparent"
  // Labels sit tight — the reference's only custom leading token — so a row
  // that carries three lines still reads as one entry.
  const label = { fontSize: theme.type.size.xs, lineHeight: theme.type.size.xs * theme.type.lineHeight.label }

  const content = (
    <>
      <PresenceDot status={props.status} />
      <View style={{ flex: 1, gap: theme.space.xxs, minWidth: 0 }}>
        <Text
          numberOfLines={1}
          style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}
        >
          {props.machine.name}
        </Text>
        <Text numberOfLines={1} style={{ ...label, color: theme.text.muted }}>
          {detail}
        </Text>
        <Text numberOfLines={1} style={{ ...label, color: statusColor }}>
          {statusLine}
        </Text>
      </View>
      {props.selected ? (
        <Text
          accessibilityElementsHidden
          importantForAccessibility="no"
          style={{ color: theme.formfield.selected, fontSize: theme.type.size.sm }}
        >
          ✓
        </Text>
      ) : null}
    </>
  )
  const style = {
    alignItems: "center" as const,
    borderRadius: theme.radius.sm,
    flexDirection: "row" as const,
    gap: theme.space.sm,
    // The floor for a touch row; a machine row is a control on the phone and a
    // list entry on the web, and both are the same component.
    minHeight: 44,
    paddingHorizontal: theme.space.md,
    paddingVertical: theme.space.sm,
  }

  if (props.onPress === undefined) return <View style={{ ...style, backgroundColor: fill(false) }}>{content}</View>
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${props.machine.name}, ${detail}, ${statusLine}`}
      accessibilityState={{ selected: props.selected }}
      onPress={props.onPress}
      style={({ pressed }) => ({ ...style, backgroundColor: fill(pressed) })}
    >
      {content}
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

/**
 * The list of paired machines above whatever the screen lists underneath:
 * every machine, its state, and the one action that adds another.
 *
 * With no machines it renders nothing. Every caller that can show an empty
 * list already owns that story — a title, an explanation and the pairing
 * action — and a second invitation here would say it twice.
 */
export function MachineStrip(props: MachineStripProps) {
  const theme = useTheme()
  if (props.machines.length === 0) return null
  return (
    <View style={{ gap: theme.space.sm, paddingHorizontal: theme.space.lg, paddingVertical: theme.space.md }}>
      <View
        style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, justifyContent: "space-between" }}
      >
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs, fontWeight: theme.type.weight.medium }}>
          Machines
        </Text>
        {props.onPair === undefined ? null : <Button label="Pair a machine" tone="secondary" onPress={props.onPair} />}
      </View>
      <View
        style={{
          borderColor: theme.border.subtle,
          borderRadius: theme.radius.lg,
          borderWidth: 1,
          overflow: "hidden",
        }}
      >
        {props.machines.map((machine, index) => (
          <View key={machine.id}>
            {index === 0 ? null : <Divider />}
            <MachineRow
              machine={machine}
              status={props.presence[machine.id] ?? machine.status}
              selected={props.selectedID === machine.id}
              onPress={props.onSelect === undefined ? undefined : () => props.onSelect?.(machine.id)}
            />
          </View>
        ))}
      </View>
    </View>
  )
}
