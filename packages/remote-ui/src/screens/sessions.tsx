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

/** The control plane's default page size for one machine's sessions. */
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

/** One session: title, machine and workspace, and state. A dashed outline marks a session that needs a person. */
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

/** Machines that did not answer. The index drops them silently, so they must be named here. */
export function silentMachines(
  machines: ReadonlyArray<RemoteMachine.Info>,
  lists: ReadonlyArray<MachineSessions>,
): ReadonlyArray<RemoteMachine.Info> {
  return machines.filter((machine) => !lists.some((list) => list.machine.id === machine.id))
}

/** Machines whose page came back full, so older sessions exist that this list does not show. */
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
  // Workspace names are fetched only for the selected machine, not for every machine.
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
      {silent.length === 0 || machineList.length === 0 ? null : (
        <View style={{ paddingBottom: theme.space.md, paddingHorizontal: theme.space.lg }}>
          <Note tone="warning" title="Some machines did not answer">
            {silent.map((machine) => machine.name).join(", ")}: their sessions are not in this list.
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
    return "Search matches titles, session ids, machine names and workspace names. Transcripts are not searched."
  if (input.scoped) return "The machine answered, and it has no sessions."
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

/** One filter target, at least 44px tall for touch. */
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
      subtitle="Every paired machine and what is running on it."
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
