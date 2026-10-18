import { useState } from "react"
import { Pressable, Text, View } from "react-native"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import {
  Button,
  ConnectionStatusLine,
  EmptyState,
  ErrorState,
  LoadingState,
  MachineStrip,
  Note,
  Row,
  Screen,
  TextField,
} from "../components/index.js"
import {
  entriesOf,
  groupSessions,
  relativeTime,
  sessionTitle,
  useMachineSessions,
  useMachines,
  useSubscription,
  useWorkspaces,
  type MachineSessions,
  type SessionEntry,
} from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"
import { sessionState, sessionStateColor, sessionStateLabel } from "../components/sessions.js"

/**
 * The session list: the phone's Home tab and the browser sidebar's body.
 *
 * The reference's session sidebar is the shape being ported — one list of
 * sessions under a search field and a filter row, and each row a card that
 * states its state in words (Working… / Need approval / Done / Interrupted /
 * relative time) together with the workspace it runs in. What does not cross is
 * the rest of that shell: no project rail, no pane tree, no session dragged onto
 * a pane edge. A phone shows one list, one session and one back gesture, so the
 * list is the hub and a session is the destination; the card that needs a person
 * is marked with the reference's dashed outline rather than a second button on
 * the row, because the row itself is what opens the decision.
 *
 * The state word and its colour come from `components/sessions.tsx`, which is
 * the one vocabulary the session screen and this list share — a row and the
 * screen it opens must never disagree about what "interrupted" looks like.
 * The card itself lives here rather than in that file because this is the only
 * list that renders one, and because a second component module would need the
 * shared barrel edited while another unit is writing to it.
 */

/** The reference's page size for a machine's sessions is the control plane's default. */
export const sessionPageSize = 50

export interface SessionCardProps {
  readonly entry: SessionEntry
  /** The caller's grouping decided this one needs a person; the card only paints it. */
  readonly needsAttention?: boolean
  readonly selected?: boolean
  /** A workspace name the caller already looked up; omitted when it does not know one. */
  readonly workspace?: string
  readonly now?: number
  readonly onPress: () => void
}

/**
 * One session, as a card. Title, the machine and workspace it runs on, and its
 * state — three lines that survive a phone, where the reference's desktop card
 * carries a harness mark, a model name and a branch on the same rows.
 *
 * The reference marks the card waiting on a person with a dashed outline; the
 * dash survives colour blindness and a greyscale screenshot, which a tinted row
 * does not.
 */
export function SessionCard(props: SessionCardProps) {
  const theme = useTheme()
  const { entry } = props
  const state = sessionState({ status: entry.session.status, outcome: entry.session.outcome })
  const color = sessionStateColor(theme, state)
  const scope = props.workspace === undefined ? entry.machineName : `${entry.machineName} · ${props.workspace}`
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${sessionTitle(entry.session)}, ${scope}, ${sessionStateLabel(state)}`}
      accessibilityState={{ selected: props.selected === true }}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor:
          props.selected === true
            ? theme.selection.default
            : props.needsAttention === true
              ? theme.background.raised
              : pressed
                ? theme.selection.hover
                : theme.background.surface,
        borderColor:
          props.selected === true
            ? theme.border.strong
            : props.needsAttention === true
              ? theme.selection.emphasis
              : theme.border.subtle,
        borderRadius: theme.radius.md,
        borderStyle: props.needsAttention === true ? "dashed" : "solid",
        borderWidth: 1,
        gap: theme.space.xxs,
        minHeight: 44,
        paddingHorizontal: theme.space.md,
        paddingVertical: theme.space.sm,
      })}
    >
      <Text numberOfLines={2} style={{ color: theme.text.primary, fontSize: theme.type.size.lg }}>
        {sessionTitle(entry.session)}
      </Text>
      <Text numberOfLines={1} style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
        {scope}
      </Text>
      <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
        <Text style={{ color, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}>
          {sessionStateLabel(state)}
        </Text>
        {state === "idle" ? null : (
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
            {relativeTime(entry.session.last_activity_at, props.now)}
          </Text>
        )}
      </View>
    </Pressable>
  )
}

export interface SessionListProps {
  readonly selectedMachineID?: string
  readonly selectedSessionID?: string
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  readonly onSelectMachine?: (machineID: string) => void
  readonly onPair?: () => void
  readonly onNewSession?: () => void
}

/** Subscribes one machine's stream while the list is on screen. */
function MachineSubscription(props: { readonly machineID: string }) {
  useSubscription(props.machineID)
  return null
}

/**
 * The four ways to narrow the list, from the reference's filter set — status
 * first because a status filter is the one a person actually reaches for on a
 * phone: "what needs me" is a different question from "what ran recently".
 */
type ListFilter = "all" | "attention" | "running" | "finished"

const filterLabels: Readonly<Record<ListFilter, string>> = {
  all: "All",
  attention: "Needs attention",
  running: "Running",
  finished: "Finished",
}

/** The entries one filter tab shows, from the same grouping the sections use. */
export function filterSessionsByTab(
  entries: ReadonlyArray<SessionEntry>,
  filter: ListFilter,
): ReadonlyArray<SessionEntry> {
  if (filter === "all") return entries
  const groups = groupSessions(entries)
  if (filter === "attention") return groups.needsAttention
  if (filter === "running") return groups.running
  return groups.recent
}

export type { ListFilter }

/** A free-text match over what the index actually carries, never session content. */
export function matchesSessionQuery(entry: SessionEntry, query: string, workspace?: string): boolean {
  const needle = query.trim().toLowerCase()
  if (needle === "") return true
  const haystack = [
    entry.session.title,
    entry.session.session_id,
    entry.session.workspace_id,
    entry.machineName,
    workspace,
  ]
    .filter((part) => part !== undefined)
    .join(" ")
    .toLowerCase()
  return haystack.includes(needle)
}

/** Workspace ids → names, for the rows the caller is showing. */
export function workspaceNames(workspaces: ReadonlyArray<RemoteFrame.Workspace>): Readonly<Record<string, string>> {
  return Object.fromEntries(workspaces.map((workspace) => [workspace.workspace_id, workspace.name]))
}

/**
 * The machines that did not answer the session read.
 *
 * The index drops an unreachable machine rather than failing the list, so this
 * is the difference between "this machine has no sessions" and "this machine
 * said nothing" — two states a session list must not merge, because only one of
 * them is the machine's own report.
 */
export function silentMachines(
  machines: ReadonlyArray<RemoteMachine.Info>,
  lists: ReadonlyArray<MachineSessions>,
): ReadonlyArray<RemoteMachine.Info> {
  return machines.filter((machine) => !lists.some((list) => list.machine.id === machine.id))
}

/**
 * The machines whose page came back full: the contract returns the newest 50
 * by default, so a full page means older sessions exist that this list does not
 * show. Saying so is the only honest option — the alternative is a list that
 * looks complete.
 */
export function cappedMachines(
  lists: ReadonlyArray<MachineSessions>,
  machineID?: string,
): ReadonlyArray<MachineSessions> {
  return lists.filter(
    (list) => (machineID === undefined || list.machine.id === machineID) && list.sessions.length >= sessionPageSize,
  )
}

export function SessionList(props: SessionListProps) {
  const theme = useTheme()
  const remote = useRemote()
  const machines = useMachines()
  const lists = useMachineSessions()
  const [machineFilter, setMachineFilter] = useState<string | undefined>(props.selectedMachineID)
  const [query, setQuery] = useState("")
  const [filter, setFilter] = useState<ListFilter>("all")
  // One request, and only for the machine the user narrowed to: a session's
  // workspace id is on the wire but its name is not, and asking every machine
  // for its workspace list to label unfiltered rows would be a request per
  // machine for a detail the row does not need.
  const spaces = useWorkspaces(machineFilter)
  const now = Date.now()

  if (lists.status === "loading" && lists.data === undefined) return <LoadingState label="Reading your machines…" />
  if (lists.status === "error" && lists.data === undefined) {
    return <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
  }

  const machineList = machines.data ?? []
  const machineSessions = lists.data ?? []
  const entries = entriesOf(machineSessions)
  const inScope = machineFilter === undefined ? entries : entries.filter((entry) => entry.machineID === machineFilter)
  const names = workspaceNames(spaces.data ?? [])
  const matched = inScope.filter((entry) =>
    matchesSessionQuery(
      entry,
      query,
      entry.session.workspace_id === undefined ? undefined : names[entry.session.workspace_id],
    ),
  )
  const groups = groupSessions(matched)
  const countOf = (tab: ListFilter) =>
    tab === "all"
      ? matched.length
      : tab === "attention"
        ? groups.needsAttention.length
        : tab === "running"
          ? groups.running.length
          : groups.recent.length
  // "All" is the only tab that shows the whole grouping; every other tab is one
  // section with its own heading, so the two never disagree about a count.
  const sections: ReadonlyArray<{ readonly label: string; readonly entries: ReadonlyArray<SessionEntry> }> =
    filter === "all"
      ? [
          { label: "Needs attention", entries: groups.needsAttention },
          { label: "Running now", entries: groups.running },
          { label: "Finished", entries: groups.recent },
        ].filter((section) => section.entries.length > 0)
      : [{ label: filterLabels[filter], entries: filterSessionsByTab(matched, filter) }]
  // A machine that did not answer is not a machine with nothing to show: the
  // screen names the missing ones instead of letting them vanish from the list.
  const silent = silentMachines(machineList, machineSessions)
  const capped = cappedMachines(machineSessions, machineFilter)
  const selectedMachine = machineList.find((machine) => machine.id === machineFilter)

  const selectMachine = (machineID: string) => {
    const next = machineID === machineFilter ? undefined : machineID
    setMachineFilter(next)
    props.onSelectMachine?.(machineID)
  }

  return (
    <View>
      {machineList.map((machine) => (
        <MachineSubscription key={machine.id} machineID={machine.id} />
      ))}
      <MachineStrip
        machines={machineList}
        presence={remote.presence}
        selectedID={machineFilter}
        onSelect={selectMachine}
        onPair={props.onPair}
      />
      {props.onNewSession === undefined ? null : (
        <View style={{ paddingBottom: theme.space.md, paddingHorizontal: theme.space.lg }}>
          <Button label="New session" onPress={props.onNewSession} />
        </View>
      )}
      {/* The note sits above the body rather than inside it: it is a fact about
          the list, not about the rows that happen to be in it, and it must still
          be said when the machines that answered turn out to have nothing. */}
      {silent.length === 0 || machineList.length === 0 ? null : (
        <View style={{ paddingBottom: theme.space.md, paddingHorizontal: theme.space.lg }}>
          <Note tone="warning" title="Some machines did not answer">
            {silent.map((machine) => machine.name).join(", ")} — their sessions are not in this list. A machine that has
            not reported is not a machine with nothing to show.
          </Note>
        </View>
      )}
      {machineList.length === 0 ? (
        <EmptyState
          title="No machines yet"
          body="Run `supercode remote pair` on a machine and approve the code it prints; its sessions appear here."
          action={props.onPair === undefined ? undefined : { label: "Pair a machine", onPress: props.onPair }}
        />
      ) : entries.length === 0 ? (
        <EmptyState
          title={silent.length === 0 ? "No sessions on these machines" : "No sessions from the machines that answered"}
          body="Start a session on a machine with the Supercode CLI or TUI and it will be listed here."
        />
      ) : (
        <View style={{ gap: theme.space.md, paddingBottom: theme.space.md }}>
          <View style={{ gap: theme.space.sm, paddingHorizontal: theme.space.lg }}>
            <TextField
              label="Find a session"
              value={query}
              onChangeText={setQuery}
              placeholder="Title, session id, machine or workspace"
            />
            {/* One row that wraps rather than a horizontal scroller: four labelled
                targets do not fit a phone's width, and a control the user cannot
                see the edge of is worse than two tidy rows. */}
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {(["all", "attention", "running", "finished"] as const).map((tab) => (
                <FilterTab
                  key={tab}
                  label={filterLabels[tab]}
                  count={countOf(tab)}
                  selected={filter === tab}
                  onPress={() => setFilter(tab)}
                />
              ))}
            </View>
            {machineFilter === undefined ? null : (
              <Row>
                <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>
                  {selectedMachine?.name ?? machineFilter}
                </Text>
                <Text
                  accessibilityRole="button"
                  onPress={() => setMachineFilter(undefined)}
                  style={{
                    color: theme.text.link,
                    fontSize: theme.type.size.sm,
                    minHeight: 44,
                    paddingVertical: theme.space.md,
                  }}
                >
                  Show every machine
                </Text>
              </Row>
            )}
          </View>
          {sections.length === 0 ? (
            <EmptyState
              title={emptyTitle({ query, filter, scoped: machineFilter !== undefined })}
              body={emptyBody({ query, filter, scoped: machineFilter !== undefined })}
            />
          ) : (
            sections.map((section) => (
              <View key={section.label} style={{ gap: theme.space.sm, paddingHorizontal: theme.space.sm }}>
                <SectionLabel label={section.label} />
                {section.entries.map((entry) => (
                  <SessionCard
                    key={`${entry.machineID}/${entry.session.session_id}`}
                    entry={entry}
                    needsAttention={groups.needsAttention.includes(entry)}
                    selected={props.selectedSessionID === entry.session.session_id}
                    workspace={entry.session.workspace_id === undefined ? undefined : names[entry.session.workspace_id]}
                    now={now}
                    onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                  />
                ))}
              </View>
            ))
          )}
          {capped.length === 0 ? null : (
            <View style={{ paddingHorizontal: theme.space.lg }}>
              <Note tone="info" title="This is the newest page">
                {capped.map((list) => list.machine.name).join(", ")} reported at least {sessionPageSize} sessions, so
                the list shows the most recent {sessionPageSize}. Older sessions are on the machine.
              </Note>
            </View>
          )}
        </View>
      )}
    </View>
  )
}

function emptyTitle(input: { query: string; filter: ListFilter; scoped: boolean }): string {
  if (input.query.trim() !== "") return `No session matches “${input.query.trim()}”`
  if (input.scoped) return "This machine has reported no sessions"
  return `Nothing under ${filterLabels[input.filter]}`
}

function emptyBody(input: { query: string; filter: ListFilter; scoped: boolean }): string {
  if (input.query.trim() !== "")
    return "Search matches titles, session ids, machine names and workspace names. It never searches a transcript, because the control plane does not index session content."
  if (input.scoped)
    return "The machine has answered, and its index holds no sessions. That is different from a machine that did not answer."
  return `This machine's sessions are in the other sections of the list, or none of them is ${filterLabels[input.filter].toLowerCase()}.`
}

function SectionLabel(props: { readonly label: string }) {
  const theme = useTheme()
  return (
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
      {props.label}
    </Text>
  )
}

/** One filter target, at the touch floor the reference's 26px rows failed. */
function FilterTab(props: {
  readonly label: string
  readonly count: number
  readonly selected: boolean
  readonly onPress: () => void
}) {
  const theme = useTheme()
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${props.label}, ${props.count} sessions`}
      accessibilityState={{ selected: props.selected }}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor: props.selected
          ? theme.selection.default
          : pressed
            ? theme.selection.hover
            : theme.background.surface,
        borderColor: props.selected ? theme.border.strong : theme.border.default,
        borderRadius: theme.radius.pill,
        borderWidth: 1,
        flexGrow: 1,
        justifyContent: "center",
        minHeight: 44,
        paddingHorizontal: theme.space.md,
      })}
    >
      <Text
        numberOfLines={1}
        style={{ color: props.selected ? theme.text.primary : theme.text.secondary, fontSize: theme.type.size.sm }}
      >
        {props.label} {props.count}
      </Text>
    </Pressable>
  )
}

export function SessionListScreen(props: SessionListProps) {
  const remote = useRemote()
  return (
    <Screen
      title="Sessions"
      subtitle="Every machine you have paired, and what is running on them."
      header={
        <ConnectionStatusLine
          state={{
            status: remote.connectionStatus,
            attempt: remote.connection?.attempt() ?? 0,
            error: remote.connection?.error(),
          }}
          onResync={
            remote.connection === undefined ? undefined : () => remote.connection?.resync("Asked from the session list")
          }
        />
      }
    >
      <SessionList {...props} />
    </Screen>
  )
}
