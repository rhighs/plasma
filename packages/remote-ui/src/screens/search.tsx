import { useState, type ReactNode } from "react"
import { Pressable, Text, useWindowDimensions, View } from "react-native"
import {
  Button,
  Chip,
  EmptyState,
  ErrorState,
  LoadingState,
  Note,
  Row,
  Screen,
  TextField,
} from "../components/index.js"
import {
  entriesOf,
  relativeTime,
  sessionTitle,
  useMachineSessions,
  useMachines,
  type SessionEntry,
} from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"
import { sessionState, sessionStateColor, sessionStateLabel } from "../components/sessions.js"

/**
 * Search and command palette: destinations, sessions and machines in one ranked
 * list. Destinations arrive as data because routing belongs to the app.
 */
export interface SearchDestination {
  readonly id: string
  readonly label: string
  readonly description?: string
  /** Extra words a query may match, e.g. "approvals" for the inbox row. */
  readonly keywords?: string
  readonly onPress: () => void
}

export interface SearchScreenProps {
  readonly onOpenSession: (machineID: string, sessionID: string) => void
  /** What the app can reach: sessions, inbox, new session, settings, pairing. */
  readonly destinations?: ReadonlyArray<SearchDestination>
}

/** A leading `>` limits the list to commands. */
export const commandPrefix = ">"

export function isCommandQuery(query: string): boolean {
  return query.trimStart().startsWith(commandPrefix)
}

function words(text: string): ReadonlyArray<string> {
  return text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((part) => part !== "")
}

/** A prefix outranks a word start, which outranks a substring. */
export function matchRank(query: string, fields: ReadonlyArray<string | undefined>): number {
  const needle = query.trim().toLowerCase()
  if (needle === "") return 1
  const haystack = fields
    .filter((field) => field !== undefined)
    .join(" ")
    .toLowerCase()
  if (haystack === "") return 0
  if (haystack.startsWith(needle)) return 4
  if (words(haystack).some((word) => word.startsWith(needle))) return 3
  if (haystack.split(/[^a-z0-9]+/).includes(needle)) return 3
  if (haystack.includes(needle)) return 1
  return 0
}

export function searchDestinations(
  destinations: ReadonlyArray<SearchDestination>,
  query: string,
): ReadonlyArray<SearchDestination> {
  const needle = query.trim().replace(/^>/, "").trim()
  // An empty command query lists every destination: a palette opened with `>`
  // is asking "what can I do", not "what starts with nothing".
  return destinations.filter(
    (destination) =>
      needle === "" || matchRank(needle, [destination.label, destination.description, destination.keywords]) > 0,
  )
}

export function searchSessionEntries(
  entries: ReadonlyArray<SessionEntry>,
  query: string,
  workspace?: (entry: SessionEntry) => string | undefined,
): ReadonlyArray<SessionEntry> {
  const needle = query.trim()
  if (needle === "") {
    return [...entries].sort((a, b) => b.session.last_activity_at - a.session.last_activity_at)
  }
  return entries
    .map((entry) => ({
      entry,
      rank: matchRank(needle, [entry.session.title, entry.session.session_id, entry.machineName, workspace?.(entry)]),
    }))
    .filter((hit) => hit.rank > 0)
    .sort((a, b) => b.rank - a.rank || b.entry.session.last_activity_at - a.entry.session.last_activity_at)
    .map((hit) => hit.entry)
}

/** How many rows of a section a phone shows before the list stops being a peek. */
export const searchSectionLimit = 8

export function SearchScreen(props: SearchScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const lists = useMachineSessions()
  const machines = useMachines()
  const { width } = useWindowDimensions()
  const [query, setQuery] = useState("")
  const [machineScope, setMachineScope] = useState<string | undefined>(undefined)

  const column = {
    alignSelf: "center" as const,
    maxWidth: width >= 900 ? 640 : 560,
    padding: theme.space.lg,
    width: "100%" as const,
  }

  if (lists.status === "loading" && lists.data === undefined) {
    return (
      <Screen title="Search" subtitle="Find a session, a machine or a command.">
        <LoadingState label="Reading the session index…" />
      </Screen>
    )
  }
  if (lists.status === "error" && lists.data === undefined) {
    return (
      <Screen title="Search" subtitle="Find a session, a machine or a command.">
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      </Screen>
    )
  }

  const machineList = machines.data ?? []
  const commandsAvailable = (props.destinations ?? []).length > 0
  const commands = searchDestinations(props.destinations ?? [], query)
  const commandMode = isCommandQuery(query)
  const scoped = entriesOf(lists.data ?? []).filter(
    (entry) => machineScope === undefined || entry.machineID === machineScope,
  )
  const sessions = commandMode ? [] : searchSessionEntries(scoped, query)
  const machineMatches = commandMode
    ? []
    : machineList.filter((machine) => matchRank(query, [machine.name, machine.hostname, machine.id]) > 0)
  const scopeName = machineList.find((machine) => machine.id === machineScope)?.name
  const empty = query.trim() === ""
  const nothingFound = !empty && sessions.length + machineMatches.length + commands.length === 0

  return (
    <Screen title="Search" subtitle="Find a session, a machine or a command.">
      <View style={column}>
        <View style={{ gap: theme.space.sm }}>
          <TextField
            label="Query"
            value={query}
            onChangeText={setQuery}
            placeholder="Session title, id, machine, or a command"
          />
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
            {commandsAvailable ? `${commandPrefix} lists only commands. ` : ""}A query matches titles, ids, machines and
            workspace names; transcripts are not searchable from here.
          </Text>
          {machineScope === undefined ? null : (
            <Row>
              <Chip label={scopeName ?? machineScope} selected />
              <Button label="Every machine" tone="quiet" onPress={() => setMachineScope(undefined)} />
            </Row>
          )}
        </View>

        {machineList.length === 0 && !commandMode ? (
          <EmptyState
            title="No machines paired"
            body="A session lives on a machine; pair one and its sessions become searchable here."
          />
        ) : nothingFound ? (
          <EmptyState
            title={`No match for “${query.trim()}”`}
            body="A query matches session titles, session ids, machine names, workspace names and commands. Nothing else is indexed, so a phrase from a transcript will not find anything."
          />
        ) : (
          <View style={{ gap: theme.space.lg, paddingTop: theme.space.lg }}>
            {commands.length === 0 ? null : (
              <Section title="Commands">
                {commands.slice(0, searchSectionLimit).map((destination) => (
                  <ResultRow
                    key={destination.id}
                    label={destination.label}
                    description={destination.description}
                    onPress={destination.onPress}
                  />
                ))}
              </Section>
            )}
            {machineMatches.length === 0 ? null : (
              <Section title="Machines">
                {machineMatches.slice(0, searchSectionLimit).map((machine) => (
                  <ResultRow
                    key={machine.id}
                    label={machine.name}
                    description={`${remote.presence[machine.id] ?? machine.status} · ${machine.id}`}
                    action="Show its sessions"
                    onPress={() => setMachineScope(machine.id)}
                  />
                ))}
              </Section>
            )}
            {sessions.length === 0 ? null : (
              <Section title={query.trim() === "" ? "Recent sessions" : "Sessions"}>
                {sessions.slice(0, searchSectionLimit).map((entry) => (
                  <SessionResult
                    key={`${entry.machineID}/${entry.session.session_id}`}
                    entry={entry}
                    onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                  />
                ))}
                {sessions.length <= searchSectionLimit ? null : (
                  <Note tone="info" title={`${sessions.length - searchSectionLimit} more`}>
                    The list shows the {searchSectionLimit} closest matches. Narrow the query, or open the session list
                    to browse everything.
                  </Note>
                )}
              </Section>
            )}
          </View>
        )}
      </View>
    </Screen>
  )
}

function Section(props: { readonly title: string; readonly children: ReactNode }) {
  const theme = useTheme()
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text
        style={{
          color: theme.text.secondary,
          fontSize: theme.type.size.sm,
          fontWeight: theme.type.weight.semibold,
          letterSpacing: 0.5,
          paddingHorizontal: theme.space.xs,
          textTransform: "uppercase",
        }}
      >
        {props.title}
      </Text>
      {props.children}
    </View>
  )
}

function ResultRow(props: {
  readonly label: string
  readonly description?: string
  readonly action?: string
  readonly onPress: () => void
}) {
  const theme = useTheme()
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={props.description === undefined ? props.label : `${props.label}, ${props.description}`}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor: pressed ? theme.selection.hover : theme.background.surface,
        borderColor: theme.border.subtle,
        borderRadius: theme.radius.md,
        borderWidth: 1,
        gap: theme.space.xxs,
        justifyContent: "center",
        minHeight: 44,
        paddingHorizontal: theme.space.md,
        paddingVertical: theme.space.sm,
      })}
    >
      <Text numberOfLines={1} style={{ color: theme.text.primary, fontSize: theme.type.size.lg }}>
        {props.label}
      </Text>
      {props.description === undefined ? null : (
        <Text numberOfLines={1} style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
          {props.description}
        </Text>
      )}
      {props.action === undefined ? null : (
        <Text style={{ color: theme.text.link, fontSize: theme.type.size.sm }}>{props.action}</Text>
      )}
    </Pressable>
  )
}

function SessionResult(props: { readonly entry: SessionEntry; readonly onPress: () => void }) {
  const theme = useTheme()
  const state = sessionState({ status: props.entry.session.status, outcome: props.entry.session.outcome })
  const label = sessionStateLabel(state)
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${sessionTitle(props.entry.session)}, ${props.entry.machineName}, ${label}`}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor: pressed ? theme.selection.hover : theme.background.surface,
        borderColor: theme.border.subtle,
        borderRadius: theme.radius.md,
        borderWidth: 1,
        gap: theme.space.xxs,
        justifyContent: "center",
        minHeight: 44,
        paddingHorizontal: theme.space.md,
        paddingVertical: theme.space.sm,
      })}
    >
      <Text numberOfLines={1} style={{ color: theme.text.primary, fontSize: theme.type.size.lg }}>
        {sessionTitle(props.entry.session)}
      </Text>
      <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
        <Text numberOfLines={1} style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
          {props.entry.machineName}
        </Text>
        <Text
          style={{
            color: sessionStateColor(theme, state),
            fontSize: theme.type.size.sm,
            fontWeight: theme.type.weight.medium,
          }}
        >
          {label}
        </Text>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
          {relativeTime(props.entry.session.last_activity_at)}
        </Text>
      </View>
    </Pressable>
  )
}
