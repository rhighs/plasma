import { useState } from "react"
import { View } from "react-native"
import { EmptyState, ErrorState, LoadingState, Screen, SessionRow, TextField } from "../components/index.js"
import { entriesOf, useMachineSessions, type SessionEntry } from "../data/index.js"

/**
 * Search across the machines this account has paired.
 *
 * It filters the session index the client already holds rather than querying a
 * server: the control plane deliberately does not index session content, so a
 * content search is not something this screen can honestly offer. What it can
 * do is find a session by title, id or machine in what the index carries.
 */
export interface SearchScreenProps {
  readonly onOpenSession: (machineID: string, sessionID: string) => void
}

function matches(entry: SessionEntry, query: string): boolean {
  const haystack = [entry.session.title, entry.session.session_id, entry.machineName].join(" ").toLowerCase()
  return haystack.includes(query)
}

export function SearchScreen(props: SearchScreenProps) {
  const [query, setQuery] = useState("")
  const lists = useMachineSessions()

  return (
    <Screen title="Search" subtitle="Find a session by title, id or machine.">
      <View style={{ gap: 12, paddingBottom: 12, paddingHorizontal: 16 }}>
        <TextField label="Query" value={query} onChangeText={setQuery} placeholder="Session title, id or machine" />
      </View>
      {lists.status === "loading" && lists.data === undefined ? (
        <LoadingState label="Reading the session index…" />
      ) : lists.status === "error" && lists.data === undefined ? (
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      ) : query.trim() === "" ? (
        <EmptyState title="Type to search" body="Titles, session ids and machine names are matched across every paired machine." />
      ) : (
        (() => {
          const results = entriesOf(lists.data ?? []).filter((entry) => matches(entry, query.trim().toLowerCase()))
          if (results.length === 0) return <EmptyState title="No match" body={`Nothing in the session index matches “${query.trim()}”.`} />
          return (
            <View>
              {results.map((entry) => (
                <SessionRow
                  key={`${entry.machineID}/${entry.session.session_id}`}
                  entry={entry}
                  onPress={() => props.onOpenSession(entry.machineID, entry.session.session_id)}
                />
              ))}
            </View>
          )
        })()
      )}
    </Screen>
  )
}
