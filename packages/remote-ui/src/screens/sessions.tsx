import { View } from "react-native"
import { EmptyState, ErrorState, LoadingState, MachineStrip, Screen, SessionGroupsView } from "../components/index.js"
import { entriesOf, groupSessions, useMachineSessions, useMachines, useSubscription } from "../data/index.js"
import { useRemote } from "../remote/index.js"

/**
 * The session list, grouped by what needs a human and then by recency. It is
 * the mobile Home tab and the web sidebar's body: one component, two frames.
 */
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

export function SessionList(props: SessionListProps) {
  const remote = useRemote()
  const machines = useMachines()
  const lists = useMachineSessions()

  if (lists.status === "loading" && lists.data === undefined) return <LoadingState label="Reading your machines…" />
  if (lists.status === "error" && lists.data === undefined) {
    return <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
  }

  const all = lists.data ?? []
  const entries = entriesOf(all)
  const groups = groupSessions(entries)

  return (
    <View>
      {(machines.data ?? []).map((machine) => (
        <MachineSubscription key={machine.id} machineID={machine.id} />
      ))}
      <MachineStrip
        machines={machines.data ?? []}
        presence={remote.presence}
        selectedID={props.selectedMachineID}
        onSelect={props.onSelectMachine}
        onPair={props.onPair}
      />
      {all.length === 0 ? (
        <EmptyState
          title="No machines yet"
          body="Run `supercode remote pair` on a machine and approve the code it prints; its sessions appear here."
          action={props.onPair === undefined ? undefined : { label: "Pair a machine", onPress: props.onPair }}
        />
      ) : entries.length === 0 ? (
        <EmptyState
          title="No sessions on these machines"
          body="Start a session on a machine with the Supercode CLI or TUI and it will be listed here."
        />
      ) : (
        <SessionGroupsView
          groups={groups}
          onOpenSession={props.onOpenSession}
          selectedSessionID={props.selectedSessionID}
        />
      )}
    </View>
  )
}

export function SessionListScreen(props: SessionListProps) {
  return (
    <Screen
      title="Sessions"
      subtitle="Every machine you have paired, and what is running on them."
    >
      <SessionList {...props} />
    </Screen>
  )
}
