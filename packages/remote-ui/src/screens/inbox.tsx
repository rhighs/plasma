import { Text, View } from "react-native"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { Button, Chip, EmptyState, ErrorState, LoadingState, Note, Row, Screen } from "../components/index.js"
import {
  entriesOf,
  filterEntries,
  groupSessions,
  sessionTitle,
  useMachineSessions,
  useMachines,
  type SessionEntry,
} from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"
import { SessionCard } from "./sessions.js"

/**
 * Approvals and finished work. A row opens its session, where an approval card stays until answered.
 * A notification opens this route filtered to one machine and session, and the filter must read correctly even when the index no longer holds the session.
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
  const remote = useRemote()
  const lists = useMachineSessions()
  const machines = useMachines()

  const filtered = props.machineID !== undefined || props.sessionID !== undefined
  const header = <InboxFilterHeader {...props} />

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

  const all = entriesOf(lists.data ?? [])
  const machineList = machines.data ?? []
  const filter = { machineID: props.machineID, sessionID: props.sessionID }
  const entries = filterEntries(all, filter)
  const groups = groupSessions(entries)
  const machine = machineList.find((candidate) => candidate.id === props.machineID)
  const status = props.machineID === undefined ? undefined : (remote.presence[props.machineID] ?? machine?.status)
  const actionable = groups.needsAttention.length + groups.running.length
  const filteredSession =
    props.sessionID === undefined ? undefined : entries.find((entry) => entry.session.session_id === props.sessionID)
  // A stale machine snapshot is said once, rather than reading as a quiet inbox.
  const stale = !filtered && machineList.some((candidate) => candidate.status !== "online")

  return (
    <Screen title="Inbox" subtitle="Approvals and finished work, newest first." header={header}>
      {machineList.length === 0 ? (
        <EmptyState
          title="No machines yet"
          body="Run `supercode remote pair` on a machine and approve the code it prints; its sessions and their approvals appear here."
          action={props.onPair === undefined ? undefined : { label: "Pair a machine", onPress: props.onPair }}
        />
      ) : props.sessionID !== undefined && filteredSession === undefined ? (
        <FilteredMiss {...props} machineStatus={status} machineKnown={machine !== undefined} />
      ) : (
        <View style={{ gap: theme.space.md, paddingBottom: theme.space.md }}>
          {stale ? (
            <View style={{ paddingHorizontal: theme.space.lg }}>
              <Note tone="info" title="This list is the last snapshot">
                Built from what each machine last published. A machine that is away cannot add to it, and its row says
                when it was last seen. Work does not disappear; it stops being news.
              </Note>
            </View>
          ) : null}
          {filteredSession === undefined ? null : (
            <View style={{ paddingHorizontal: theme.space.sm }}>
              <SessionCard
                entry={filteredSession}
                needsAttention={groups.needsAttention.includes(filteredSession)}
                onPress={() => props.onOpenSession(filteredSession.machineID, filteredSession.session.session_id)}
              />
            </View>
          )}
          {entries.length === 0 ? (
            <EmptyState
              title={filtered ? "Nothing on this machine" : "Nothing in the inbox"}
              body={`${filtered ? "This machine has" : "No session here has"} nothing running or failed, and no approval is pending. An approval stays visible and answerable while the machine is connected; only non-prompt dialogs expire.`}
            />
          ) : (
            <>
              {actionable === 0 ? (
                <View style={{ paddingHorizontal: theme.space.lg }}>
                  <Note tone="info" title="Nothing needs a decision">
                    Finished work shows below. Approvals appear at the top of this list as durable cards, and stay until
                    they are answered.
                  </Note>
                </View>
              ) : null}
              <InboxSection
                title="Needs attention"
                explanation={
                  filtered
                    ? undefined
                    : "A failed session needs a decision. An approval joins this section when its machine publishes it, and stays until answered."
                }
                entries={groups.needsAttention}
                attention
                onOpenSession={props.onOpenSession}
              />
              <InboxSection title="Running now" entries={groups.running} onOpenSession={props.onOpenSession} />
              <InboxSection title="Finished" entries={groups.recent} onOpenSession={props.onOpenSession} />
            </>
          )}
          <View style={{ paddingHorizontal: theme.space.lg }}>
            <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
              The control plane keeps the metadata of every session and none of its content, so this list can be read
              with a machine offline. The transcript needs the machine.
            </Text>
          </View>
        </View>
      )}
    </Screen>
  )
}

/** The filter the route carries, named with what the index knows about it. */
function InboxFilterHeader(props: InboxScreenProps) {
  const theme = useTheme()
  const lists = useMachineSessions()
  const machines = useMachines()
  if (props.machineID === undefined && props.sessionID === undefined) return null
  const machine = (machines.data ?? []).find((candidate) => candidate.id === props.machineID)
  const entry =
    props.sessionID === undefined
      ? undefined
      : entriesOf(lists.data ?? []).find(
          (candidate) =>
            (props.machineID === undefined || candidate.machineID === props.machineID) &&
            candidate.session.session_id === props.sessionID,
        )
  return (
    <View style={{ gap: theme.space.sm }}>
      <Row>
        <Chip label={machine?.name ?? props.machineID ?? "every machine"} tone="info" />
        {props.sessionID === undefined ? null : (
          <Chip label={entry === undefined ? props.sessionID : sessionTitle(entry.session)} tone="info" />
        )}
        {props.onClearFilter === undefined ? null : (
          <Button label="Show every machine" tone="quiet" onPress={props.onClearFilter} />
        )}
      </Row>
      <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
        A notification opens this screen filtered to the machine and session it names.
      </Text>
    </View>
  )
}

/** The filtered route matched nothing in the index. That is not the same as "nothing needs attention". */
function FilteredMiss(props: {
  readonly machineID?: string
  readonly sessionID?: string
  readonly machineKnown: boolean
  readonly machineStatus?: RemoteMachine.Status
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  readonly onClearFilter?: () => void
}) {
  const theme = useTheme()
  const title = props.machineKnown ? "This session is not in the index" : "This machine is not in your account"
  const body = props.machineKnown
    ? props.machineStatus === "offline"
      ? "The machine is away, so this is its last published snapshot, which does not list this session. A session that still exists will reappear when the machine reports again."
      : "The machine's last snapshot does not list this session. A session that was deleted, or one started after that snapshot, looks like this."
    : "The link names a machine this account does not hold a key for. It may have been unpaired, or the link may belong to another account."
  return (
    <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
      <Note tone="warning" title={title}>
        {body}
      </Note>
      {props.machineID === undefined || props.sessionID === undefined ? null : (
        <Row>
          <Button
            label="Open the session anyway"
            tone="secondary"
            onPress={() => props.onOpenSession(props.machineID ?? "", props.sessionID ?? "")}
          />
        </Row>
      )}
      {props.onClearFilter === undefined ? null : (
        <Row>
          <Button label="Show every machine" tone="quiet" onPress={props.onClearFilter} />
        </Row>
      )}
    </View>
  )
}

/** One inbox section. Needs-attention rows get the approval card style. */
function InboxSection(props: {
  readonly title: string
  readonly explanation?: string
  readonly entries: ReadonlyArray<SessionEntry>
  readonly attention?: boolean
  readonly onOpenSession: (machineID: string, sessionID: string) => void
}) {
  const theme = useTheme()
  if (props.entries.length === 0) return null
  return (
    <View style={{ gap: theme.space.sm, paddingHorizontal: theme.space.sm }}>
      <Text
        style={{
          color: theme.text.secondary,
          fontSize: theme.type.size.sm,
          fontWeight: theme.type.weight.semibold,
          letterSpacing: 0.5,
          paddingHorizontal: theme.space.md,
          paddingTop: theme.space.sm,
          textTransform: "uppercase",
        }}
      >
        {props.title} {props.entries.length}
      </Text>
      {props.explanation === undefined ? null : (
        <Text
          style={{
            color: theme.text.muted,
            fontSize: theme.type.size.sm,
            lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
            paddingHorizontal: theme.space.md,
          }}
        >
          {props.explanation}
        </Text>
      )}
      {props.entries.map((entry) => (
        <SessionCard
          key={`${entry.machineID}/${entry.session.session_id}`}
          entry={entry}
          needsAttention={props.attention === true}
          onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
        />
      ))}
    </View>
  )
}
