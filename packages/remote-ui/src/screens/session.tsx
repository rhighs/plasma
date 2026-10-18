import { Text, View } from "react-native"
import {
  Button,
  ConnectionStatusLine,
  EmptyState,
  ErrorState,
  LoadingState,
  Note,
  PresenceDot,
  Screen,
} from "../components/index.js"
import { sessionViewColor, sessionViewLabel, sessionViewNote, sessionViewState } from "../components/sessions.js"
import {
  Transcript,
  rowsOf,
  type TranscriptChange,
  type TranscriptRow,
  type TranscriptState,
} from "../components/transcript.js"
import { entriesOf, relativeTime, sessionTitle, useMachineSessions, useSubscription } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * One session, from the session URL both clients agree on: the live transcript.
 *
 * The screen leads with the session's state, and that state is deliberately a
 * vocabulary rather than a colour: the machine being offline, the reader's link
 * reconnecting, a session with nothing in it, a failed run, an interrupted one
 * and a run in progress are six different sentences, and a port that collapses
 * two of them is worse than no port.
 *
 * The transcript itself arrives as a `TranscriptState`, which the app owns —
 * the shared socket's frames are the app's to route. When the app has none to
 * hand over, the screen says exactly that instead of rendering an empty
 * transcript, because "we hold no messages" and "there are no messages" are not
 * the same claim.
 */
export interface SessionScreenProps {
  readonly machineID: string
  readonly sessionID: string
  /** Opens the changes screen, optionally at the file a tool touched. */
  readonly onOpenDiff: (file?: string) => void
  readonly onBack?: () => void
  /** The live transcript, when the app has one to give. */
  readonly transcript?: TranscriptState
  /** A pending approval, once the approvals feed has confirmed one. */
  readonly awaitingApproval?: boolean
}

export function SessionScreen(props: SessionScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const lists = useMachineSessions()
  useSubscription(props.machineID, props.sessionID)

  const back = props.onBack === undefined ? undefined : <Button label="Back" tone="quiet" onPress={props.onBack} />
  if (lists.status === "loading" && lists.data === undefined) {
    return (
      <Screen title="Session" header={back}>
        <LoadingState label="Reading the session…" />
      </Screen>
    )
  }
  if (lists.status === "error" && lists.data === undefined) {
    return (
      <Screen title="Session" header={back}>
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      </Screen>
    )
  }

  const entry = entriesOf(lists.data ?? []).find(
    (candidate) => candidate.machineID === props.machineID && candidate.session.session_id === props.sessionID,
  )
  if (entry === undefined) {
    return (
      <Screen title="Session" header={back}>
        <EmptyState
          title="This session is not in the index"
          body="The machine's last snapshot does not list it. A session that was deleted, or a machine that has never reported since it was paired, looks like this; it is not an empty transcript."
        />
      </Screen>
    )
  }

  const session = entry.session
  const machineStatus = remote.presence[entry.machineID] ?? entry.machineStatus
  const rows: ReadonlyArray<TranscriptRow> = props.transcript === undefined ? [] : rowsOf(props.transcript)
  const held = props.transcript?.entries.filter((item) => item.kind === "message").length
  const view = sessionViewState({
    machine: machineStatus,
    connection: remote.connectionStatus,
    status: session.status,
    outcome: session.outcome,
    awaitingApproval: props.awaitingApproval,
    ...(held === undefined ? {} : { messages: held }),
  })
  const changes = changesOf(rows)
  const note = sessionViewNote(view)

  return (
    <View style={{ backgroundColor: theme.background.canvas, flex: 1 }}>
      <View
        style={{
          borderBottomColor: theme.border.subtle,
          borderBottomWidth: 1,
          gap: theme.space.sm,
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
        }}
      >
        <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
          <PresenceDot status={machineStatus} />
          <Text
            accessibilityRole="header"
            numberOfLines={1}
            style={{
              color: theme.text.primary,
              flexShrink: 1,
              fontSize: theme.type.size.lg,
              fontWeight: theme.type.weight.semibold,
            }}
          >
            {sessionTitle(session)}
          </Text>
        </View>
        <View style={{ alignItems: "center", flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <Text
            style={{
              color: sessionViewColor(theme, view),
              fontSize: theme.type.size.sm,
              fontWeight: theme.type.weight.medium,
            }}
          >
            {sessionViewLabel(view)}
          </Text>
          <Text numberOfLines={1} style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
            {entry.machineName}
          </Text>
          <Text style={{ color: theme.text.faint, fontSize: theme.type.size.xs }}>
            {props.sessionID} · {relativeTime(session.last_activity_at)}
          </Text>
        </View>
        <ConnectionStatusLine
          state={{
            status: remote.connectionStatus,
            attempt: remote.connection?.attempt() ?? 0,
            error: remote.connection?.error(),
          }}
          onResync={
            remote.connection === undefined ? undefined : () => remote.connection?.resync("Asked from the session view")
          }
        />
        {back === undefined ? undefined : <View style={{ flexDirection: "row" }}>{back}</View>}
      </View>

      <View style={{ flex: 1 }}>
        {note === undefined ? null : (
          <View style={{ paddingHorizontal: theme.space.lg, paddingTop: theme.space.md }}>
            <Note tone={note.tone} title={note.title}>
              {note.body}
            </Note>
          </View>
        )}
        {props.transcript === undefined ? (
          <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
            <Note tone="info" title="Live messages are not streaming yet">
              Session snapshots arrive from the machine; its event stream does not publish message frames yet, so this
              view shows the session's last known state rather than a transcript. The connection above is real: a drop
              here is a connection state, not a failed session.
            </Note>
            <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
              When the machine publishes message frames they render here as turns — the prompt, the work folded behind
              one line, the answer — with a gap marked wherever the stream lost messages.
            </Text>
          </View>
        ) : rows.length === 0 ? (
          <View style={{ padding: theme.space.lg }}>
            <EmptyState
              title="Nothing in this session yet"
              body="The machine reports this session and holds no messages for it. Prompts and replies appear here as they arrive."
            />
          </View>
        ) : (
          <Transcript rows={rows} running={session.status === "running"} onOpenFile={props.onOpenDiff} />
        )}
      </View>

      <View
        style={{
          borderTopColor: theme.border.subtle,
          borderTopWidth: 1,
          gap: theme.space.sm,
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
        }}
      >
        <View
          style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, justifyContent: "space-between" }}
        >
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
            {changes.length === 0
              ? "Changes since this session's last turn"
              : `${changes.length} ${changes.length === 1 ? "file" : "files"} changed`}
          </Text>
          <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
            {changes.length === 0 ? null : (
              <>
                <Text style={{ color: theme.diff.added.text, fontSize: theme.type.size.xs }}>
                  +{totalOf(changes, "additions")}
                </Text>
                <Text style={{ color: theme.diff.removed.text, fontSize: theme.type.size.xs }}>
                  -{totalOf(changes, "deletions")}
                </Text>
              </>
            )}
          </View>
        </View>
        <View style={{ flexDirection: "row" }}>
          <Button label="Review changes" tone="secondary" onPress={() => props.onOpenDiff()} />
        </View>
      </View>
    </View>
  )
}

/** The files the transcript's tool rows touched, one entry per file. */
function changesOf(rows: ReadonlyArray<TranscriptRow>): ReadonlyArray<TranscriptChange> {
  const byFile = new Map<string, TranscriptChange>()
  for (const row of rows) {
    if (row.kind !== "tool") continue
    for (const change of row.changes) byFile.set(change.file, change)
  }
  return [...byFile.values()]
}

function totalOf(changes: ReadonlyArray<TranscriptChange>, side: "additions" | "deletions"): number {
  return changes.reduce((total, change) => total + change[side], 0)
}
