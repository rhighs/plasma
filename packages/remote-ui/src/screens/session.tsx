import { Text, View } from "react-native"
import { Button, ConnectionStatusLine, EmptyState, ErrorState, LoadingState, Note, PresenceDot, Screen } from "../components/index.js"
import { entriesOf, relativeTime, sessionTitle, useMachineSessions, useSubscription } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * One session, from the session URL both clients agree on.
 *
 * What this view can honestly show today is the index's view of the session —
 * status, outcome, last activity, the machine it runs on — plus its own
 * connection state. The transcript is the unit that follows; this screen is
 * where it lands, and it already subscribes to the session so the live channel
 * is wired when the machine start publishing.
 */
export interface SessionScreenProps {
  readonly machineID: string
  readonly sessionID: string
  readonly onOpenDiff: () => void
  readonly onBack?: () => void
}

export function SessionScreen(props: SessionScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const lists = useMachineSessions()
  useSubscription(props.machineID, props.sessionID)

  if (lists.status === "loading" && lists.data === undefined) {
    return (
      <Screen title="Session" header={props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />}>
        <LoadingState label="Reading the session…" />
      </Screen>
    )
  }
  if (lists.status === "error" && lists.data === undefined) {
    return (
      <Screen title="Session" header={props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />}>
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      </Screen>
    )
  }

  const entry = entriesOf(lists.data ?? []).find(
    (candidate) => candidate.machineID === props.machineID && candidate.session.session_id === props.sessionID,
  )
  if (entry === undefined) {
    return (
      <Screen title="Session" header={props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />}>
        <EmptyState
          title="This session is not in the index"
          body="The machine's last snapshot does not list it. A session that was deleted, or a machine that has never reported since it was paired, looks like this; it is not an empty transcript."
        />
      </Screen>
    )
  }

  const session = entry.session
  return (
    <Screen
      title={sessionTitle(session)}
      subtitle={`${entry.machineName} · ${props.sessionID}`}
      header={
        <View style={{ gap: theme.space.sm }}>
          <ConnectionStatusLine
            state={{ status: remote.connectionStatus, attempt: remote.connection?.attempt() ?? 0, error: remote.connection?.error() }}
            onResync={remote.connection === undefined ? undefined : () => remote.connection?.resync("Asked from the session view")}
          />
          {props.onBack === undefined ? null : <Button label="All sessions" tone="quiet" onPress={props.onBack} />}
        </View>
      }
    >
      <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
        <View style={{ flexDirection: "row", gap: theme.space.lg, flexWrap: "wrap" }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
            <PresenceDot status={remote.presence[entry.machineID] ?? entry.machineStatus} />
            <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
              {entry.machineStatus === "online" ? "Machine online" : `Machine ${entry.machineStatus}`}
            </Text>
          </View>
          <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
            {session.status === "running" ? "Running" : `Idle · ${session.outcome ?? "no outcome yet"}`}
          </Text>
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
            Last activity {relativeTime(session.last_activity_at)}
          </Text>
        </View>

        <Note tone="info" title="Live messages are not streaming yet">
          Session snapshots arrive from the machine; its event stream does not publish message frames yet, so this view
          shows the session's last known state rather than a transcript. The connection above is real: a drop here is a
          connection state, not a failed session.
        </Note>

        <View style={{ flexDirection: "row" }}>
          <Button label="View changes" tone="secondary" onPress={props.onOpenDiff} />
        </View>
      </View>
    </Screen>
  )
}
