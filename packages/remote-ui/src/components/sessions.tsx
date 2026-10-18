import { Pressable, Text, View } from "react-native"
import type { Connection } from "@supercode/remote-client"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { useTheme, type Theme } from "../theme/index.js"
import { relativeTime, sessionTitle } from "../data/format.js"
import type { SessionEntry, SessionGroups } from "../data/sessions.js"
import { PresenceDot, machineStatusLabel } from "./machines.js"

/**
 * A session row, the grouped list they form, and the one state vocabulary both
 * share.
 *
 * The reference's session list is where a reader triages: a row names the work,
 * the machine it runs on, and its state, and the state is the loudest thing on
 * it because a session that needs a person is the reason the list is open. Its
 * state tones are the theme's `status` family; a row never paints a state with
 * a colour of its own.
 *
 * The same vocabulary answers the session screen, so a row and the screen it
 * opens can never disagree about what "interrupted" looks like.
 */

export type SessionState = "running" | "awaiting-approval" | "failed" | "interrupted" | "done" | "idle"

export interface SessionStateInput {
  readonly status: "running" | "idle"
  readonly outcome?: "succeeded" | "failed" | "interrupted"
  /** A pending approval, once the approvals feed has confirmed one. */
  readonly awaitingApproval?: boolean
}

/**
 * What the session itself is doing.
 *
 * A pending approval outranks a run in progress: the work is stopped until a
 * person answers, and a row that says "Working…" through a wait is the one
 * thing this list exists not to do.
 */
export function sessionState(input: SessionStateInput): SessionState {
  if (input.awaitingApproval === true) return "awaiting-approval"
  if (input.status === "running") return "running"
  if (input.outcome === "failed") return "failed"
  if (input.outcome === "interrupted") return "interrupted"
  if (input.outcome === "succeeded") return "done"
  return "idle"
}

export function sessionStateLabel(state: SessionState): string {
  if (state === "running") return "Working…"
  if (state === "awaiting-approval") return "Needs approval"
  if (state === "failed") return "Failed"
  if (state === "interrupted") return "Interrupted"
  if (state === "done") return "Done"
  return "Idle"
}

/**
 * The state's colour, from the status ladder the theme keeps for exactly this.
 *
 * An interrupted turn takes the warning tone rather than the approval amber:
 * both are work that stopped, but only one of them is waiting on an answer.
 */
export function sessionStateColor(theme: Theme, state: SessionState): string {
  if (state === "running") return theme.status.working
  if (state === "awaiting-approval") return theme.status.needsInput
  if (state === "failed") return theme.status.failed
  if (state === "interrupted") return theme.feedback.warning.text
  if (state === "done") return theme.status.done
  return theme.status.idle
}

/**
 * What a session screen leads with: the session's own state with the machine
 * and the reader's link folded in, because those are the two facts that make
 * the rest of the screen stale.
 *
 * Every value is a different sentence on purpose. "Offline" is the machine
 * being away, "reconnecting" is our link, "empty" is a reachable session with
 * nothing in it yet, and a run that failed is none of those.
 */
export type SessionViewState = SessionState | "unpaired" | "offline" | "connecting" | "reconnecting" | "empty"

export interface SessionViewInput extends SessionStateInput {
  readonly machine: RemoteMachine.Status
  readonly connection: Connection.Status
  /**
   * How many messages the reader holds. Omitted when the client has no
   * transcript at all, because then emptiness is unknown rather than true.
   */
  readonly messages?: number
}

export function sessionViewState(input: SessionViewInput): SessionViewState {
  if (input.machine === "revoked") return "unpaired"
  if (input.machine === "offline") return "offline"
  if (input.connection === "connecting") return "connecting"
  if (input.connection === "reconnecting") return "reconnecting"
  const state = sessionState(input)
  if (state !== "idle") return state
  if (input.messages === 0) return "empty"
  return "idle"
}

export function sessionViewLabel(state: SessionViewState): string {
  if (state === "unpaired") return "Unpaired"
  if (state === "offline") return "Machine offline"
  if (state === "connecting") return "Connecting…"
  if (state === "reconnecting") return "Reconnecting"
  if (state === "empty") return "Empty"
  return sessionStateLabel(state)
}

export function sessionViewColor(theme: Theme, state: SessionViewState): string {
  if (state === "unpaired") return theme.status.refused
  if (state === "offline") return theme.status.idle
  if (state === "connecting" || state === "reconnecting") return theme.feedback.warning.text
  if (state === "empty") return theme.status.draft
  return sessionStateColor(theme, state)
}

export interface SessionViewNote {
  readonly tone: "info" | "warning" | "danger"
  readonly title: string
  readonly body: string
}

/**
 * The explanation a state owes the reader, when it owes one.
 *
 * A state that only looks different but reads the same is a state collapsed in
 * everything but colour, so each of these is the state's own sentence rather
 * than a shared "something is wrong".
 */
export function sessionViewNote(state: SessionViewState): SessionViewNote | undefined {
  if (state === "unpaired") {
    return {
      tone: "danger",
      title: "This machine was unpaired",
      body: "Its access was revoked, so this client can no longer read or drive it. The sessions on the machine itself are untouched.",
    }
  }
  if (state === "offline") {
    return {
      tone: "warning",
      title: "The machine is offline",
      body: "Nothing here says the work failed: the session cannot be read or driven until the machine comes back, and this is the last state it published.",
    }
  }
  if (state === "connecting") {
    return {
      tone: "info",
      title: "Connecting",
      body: "The link to the control plane has not opened yet, so the session's last known state is all there is to show.",
    }
  }
  if (state === "reconnecting") {
    return {
      tone: "warning",
      title: "Reconnecting",
      body: "The link to the control plane dropped. What is shown is the session's last known state; it is not live until the link returns.",
    }
  }
  if (state === "awaiting-approval") {
    return {
      tone: "warning",
      title: "Waiting on a decision",
      body: "A tool asked for permission and the turn is held until it is answered from the approvals inbox.",
    }
  }
  if (state === "failed") {
    return {
      tone: "danger",
      title: "The last turn failed",
      body: "The machine reported a failed outcome for this session's last turn.",
    }
  }
  if (state === "interrupted") {
    return {
      tone: "warning",
      title: "The last turn was interrupted",
      body: "Work stopped before it finished. Whatever was written is kept, and continuing takes a new prompt.",
    }
  }
  return undefined
}

export interface SessionRowProps {
  readonly entry: SessionEntry
  readonly selected?: boolean
  readonly onPress: () => void
}

export function SessionRow(props: SessionRowProps) {
  const theme = useTheme()
  const { entry } = props
  const state = sessionState({ status: entry.session.status, outcome: entry.session.outcome })
  const color = sessionStateColor(theme, state)
  const fill = (pressed: boolean) =>
    props.selected === true ? theme.selection.default : pressed ? theme.selection.hover : "transparent"
  // Labels sit tight — the reference's only custom leading token — so a row
  // that carries three lines still reads as one entry.
  const label = { fontSize: theme.type.size.xs, lineHeight: theme.type.size.xs * theme.type.lineHeight.label }
  // A row says which machine it runs on and, when that machine is away, that it
  // is away: the same work reads differently on a machine that will answer.
  const machine =
    entry.machineStatus === "online"
      ? entry.machineName
      : `${entry.machineName} · ${machineStatusLabel(entry.machineStatus)}`

  const content = (
    <>
      <PresenceDot status={entry.machineStatus} />
      <View style={{ flex: 1, gap: theme.space.xxs, minWidth: 0 }}>
        <Text
          numberOfLines={1}
          style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}
        >
          {sessionTitle(entry.session)}
        </Text>
        <Text numberOfLines={1} style={{ ...label, color: theme.text.muted }}>
          {machine}
        </Text>
        <View style={{ alignItems: "center", flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <Text style={{ ...label, color, fontWeight: theme.type.weight.medium }}>{sessionStateLabel(state)}</Text>
          <Text style={{ ...label, color: theme.text.muted }}>{relativeTime(entry.session.last_activity_at)}</Text>
        </View>
      </View>
    </>
  )
  const style = {
    alignItems: "center" as const,
    borderRadius: theme.radius.sm,
    flexDirection: "row" as const,
    gap: theme.space.sm,
    // The floor for a touch row; a session row is a control on the phone and a
    // list entry on the web, and both are the same component.
    minHeight: 44,
    paddingHorizontal: theme.space.md,
    paddingVertical: theme.space.sm,
  }

  return (
    <Pressable
      accessibilityLabel={`${sessionTitle(entry.session)}, ${machine}, ${sessionStateLabel(state)}, ${relativeTime(entry.session.last_activity_at)}`}
      accessibilityRole="button"
      accessibilityState={{ selected: props.selected === true }}
      onPress={props.onPress}
      style={({ pressed }) => ({ ...style, backgroundColor: fill(pressed) })}
    >
      {content}
    </Pressable>
  )
}

function Section(props: {
  readonly title: string
  readonly entries: ReadonlyArray<SessionEntry>
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  readonly selectedSessionID?: string
}) {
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
      <Section
        title="Needs attention"
        entries={props.groups.needsAttention}
        onOpenSession={props.onOpenSession}
        selectedSessionID={props.selectedSessionID}
      />
      <Section
        title="Running"
        entries={props.groups.running}
        onOpenSession={props.onOpenSession}
        selectedSessionID={props.selectedSessionID}
      />
      <Section
        title="Recent"
        entries={props.groups.recent}
        onOpenSession={props.onOpenSession}
        selectedSessionID={props.selectedSessionID}
      />
    </View>
  )
}
