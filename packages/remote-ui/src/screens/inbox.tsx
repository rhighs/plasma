import { Text, View } from "react-native"
import { Chip, EmptyState, ErrorState, LoadingState, Note, Row, Screen, SessionRow } from "../components/index.js"
import { entriesOf, filterEntries, groupSessions, useMachineSessions } from "../data/index.js"
import { useTheme } from "../theme/index.js"

/**
 * The durable inbox: the mobile Activity tab and the web approvals surface.
 *
 * Everything that needs a human lands here first, and a notification tap lands
 * on this route filtered to its machine and session rather than on Home. Today
 * the actionable items are sessions the index reports as failed and work still
 * running; pending approvals join the top group when the machine publishes
 * permission events, which is why the filter is part of the route now.
 */
export interface InboxScreenProps {
  readonly machineID?: string
  readonly sessionID?: string
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  readonly onClearFilter?: () => void
  readonly onPair?: () => void
}

export function InboxScreen(props: InboxScreenProps) {
  const theme = useTheme()
  const lists = useMachineSessions()

  const filtered = props.machineID === undefined && props.sessionID === undefined
  const header = (
    <View style={{ gap: theme.space.sm }}>
      {filtered ? null : (
        <Row>
          {props.machineID === undefined ? null : <Chip label={`machine ${props.machineID}`} tone="info" />}
          {props.sessionID === undefined ? null : <Chip label={`session ${props.sessionID}`} tone="info" />}
          {props.onClearFilter === undefined ? null : (
            <Text onPress={props.onClearFilter} style={{ color: theme.text.link, fontSize: theme.type.size.sm }}>
              Show all machines
            </Text>
          )}
        </Row>
      )}
    </View>
  )

  if (lists.status === "loading" && lists.data === undefined) {
    return (
      <Screen title="Inbox" header={header}>
        <LoadingState label="Reading the session index…" />
      </Screen>
    )
  }
  if (lists.status === "error" && lists.data === undefined) {
    return (
      <Screen title="Inbox" header={header}>
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      </Screen>
    )
  }

  const entries = filterEntries(entriesOf(lists.data ?? []), { machineID: props.machineID, sessionID: props.sessionID })
  const groups = groupSessions(entries)
  const actionable = groups.needsAttention.length + groups.running.length

  return (
    <Screen title="Inbox" subtitle="Approvals and finished work, newest first." header={header}>
      {entries.length === 0 ? (
        <EmptyState
          title={filtered ? "Nothing needs attention" : "Nothing in the inbox"}
          body={
            filtered
              ? "No session on this machine is running or has failed, and no approval is pending. This list never hides a failure behind a success."
              : "Paired machines report their sessions here. An approval card stays visible and answerable while the machine is connected; only non-prompt dialogs expire."
          }
          action={props.onPair === undefined ? undefined : { label: "Pair a machine", onPress: props.onPair }}
        />
      ) : (
        <View>
          {actionable === 0 ? (
            <View style={{ padding: theme.space.lg }}>
              <Note tone="info" title="Nothing needs a decision">
                Finished and failed work shows below. Approvals appear at the top of this list as durable cards.
              </Note>
            </View>
          ) : null}
          {groups.needsAttention.length === 0 ? null : (
            <View>
              <SectionLabel label="Needs attention" />
              {groups.needsAttention.map((entry) => (
                <SessionRow
                  key={`${entry.machineID}/${entry.session.session_id}`}
                  entry={entry}
                  onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                />
              ))}
            </View>
          )}
          {groups.running.length === 0 ? null : (
            <View>
              <SectionLabel label="Running now" />
              {groups.running.map((entry) => (
                <SessionRow
                  key={`${entry.machineID}/${entry.session.session_id}`}
                  entry={entry}
                  onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                />
              ))}
            </View>
          )}
          {groups.recent.length === 0 ? null : (
            <View>
              <SectionLabel label="Finished" />
              {groups.recent.map((entry) => (
                <SessionRow
                  key={`${entry.machineID}/${entry.session.session_id}`}
                  entry={entry}
                  onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                />
              ))}
            </View>
          )}
        </View>
      )}
    </Screen>
  )
}

function SectionLabel(props: { readonly label: string }) {
  const theme = useTheme()
  return (
    <Text
      style={{
        color: theme.text.secondary,
        fontSize: theme.type.size.xs,
        fontWeight: theme.type.weight.semibold,
        letterSpacing: 0.5,
        paddingHorizontal: theme.space.lg,
        paddingTop: theme.space.md,
        textTransform: "uppercase",
      }}
    >
      {props.label}
    </Text>
  )
}
