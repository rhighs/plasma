import { Pressable, Text, View } from "react-native"
import { useTheme } from "../theme/index.js"
import { relativeTime, sessionTitle } from "../data/format.js"
import type { SessionEntry, SessionGroups } from "../data/sessions.js"

/**
 * A session row and the grouped list they form.
 *
 * A row states the machine it runs on, its outcome, and how long ago it moved;
 * the needs-attention marker is a badge on the row rather than a separate
 * screen, and the row's own CTA (review / resume) arrives with the session
 * surfaces.
 */

export interface SessionRowProps {
  readonly entry: SessionEntry
  readonly selected?: boolean
  readonly onPress: () => void
}

export function SessionRow(props: SessionRowProps) {
  const theme = useTheme()
  const { entry } = props
  const tone =
    entry.session.status === "running"
      ? theme.feedback.info
      : entry.session.outcome === "failed"
        ? theme.feedback.danger
        : entry.session.outcome === "interrupted"
          ? theme.feedback.warning
          : entry.session.outcome === "succeeded"
            ? theme.feedback.success
            : undefined
  const state = entry.session.status === "running" ? "Running" : (entry.session.outcome ?? "Idle")

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected: props.selected === true }}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor: props.selected === true || pressed ? theme.background.raised : "transparent",
        borderRadius: theme.radius.sm,
        gap: theme.space.xs,
        minHeight: 44,
        paddingHorizontal: theme.space.md,
        paddingVertical: theme.space.sm,
      })}
    >
      <Text numberOfLines={1} style={{ color: theme.text.primary, fontSize: theme.type.size.md }}>
        {sessionTitle(entry.session)}
      </Text>
      <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }} numberOfLines={1}>
          {entry.machineName}
        </Text>
        <Text
          style={{
            color: tone?.text ?? theme.text.muted,
            fontSize: theme.type.size.xs,
            fontWeight: theme.type.weight.medium,
          }}
        >
          {state}
        </Text>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
          {relativeTime(entry.session.last_activity_at)}
        </Text>
      </View>
    </Pressable>
  )
}

function Section(props: { readonly title: string; readonly entries: ReadonlyArray<SessionEntry>; readonly onOpenSession: (machineID: string, sessionID: string) => void; readonly selectedSessionID?: string }) {
  const theme = useTheme()
  if (props.entries.length === 0) return null
  return (
    <View style={{ gap: theme.space.xs, paddingHorizontal: theme.space.sm }}>
      <Text
        style={{
          color: theme.text.secondary,
          fontSize: theme.type.size.xs,
          fontWeight: theme.type.weight.semibold,
          letterSpacing: 0.5,
          paddingHorizontal: theme.space.md,
          paddingTop: theme.space.md,
          textTransform: "uppercase",
        }}
      >
        {props.title}
      </Text>
      {props.entries.map((entry) => (
        <SessionRow
          key={`${entry.machineID}/${entry.session.session_id}`}
          entry={entry}
          selected={props.selectedSessionID === entry.session.session_id}
          onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
        />
      ))}
    </View>
  )
}

export interface SessionGroupsViewProps {
  readonly groups: SessionGroups
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  readonly selectedSessionID?: string
}

/** Needs-attention first, then running, then everything else by recency. */
export function SessionGroupsView(props: SessionGroupsViewProps) {
  return (
    <View>
      <Section title="Needs attention" entries={props.groups.needsAttention} onOpenSession={props.onOpenSession} selectedSessionID={props.selectedSessionID} />
      <Section title="Running" entries={props.groups.running} onOpenSession={props.onOpenSession} selectedSessionID={props.selectedSessionID} />
      <Section title="Recent" entries={props.groups.recent} onOpenSession={props.onOpenSession} selectedSessionID={props.selectedSessionID} />
    </View>
  )
}
