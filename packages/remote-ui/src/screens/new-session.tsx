import { useState } from "react"
import { Pressable, Text, View } from "react-native"
import { EmptyState, ErrorState, LoadingState, MachineStrip, Note, Screen, TextField } from "../components/index.js"
import { relativeTime, useMachines, useWorkspaces } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Start a session on a chosen workspace.
 *
 * A workspace is a location the machine can run in, addressed by an opaque id;
 * the client never sends a path. The prompt may be prefilled from the link that
 * opened this route (`prompt`, `repository`), which is how a URL starts work
 * rather than only opening a screen.
 */
export interface NewSessionScreenProps {
  readonly initialMachineID?: string
  readonly initialPrompt?: string
  readonly onOpenSettings?: () => void
}

export function NewSessionScreen(props: NewSessionScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const machines = useMachines()
  const [machineID, setMachineID] = useState(props.initialMachineID)
  const [workspaceID, setWorkspaceID] = useState<string | undefined>(undefined)
  const [prompt, setPrompt] = useState(props.initialPrompt ?? "")
  const spaces = useWorkspaces(machineID ?? machines.data?.[0]?.id)
  const selected = machineID ?? machines.data?.[0]?.id

  return (
    <Screen title="New session" subtitle="Pick a machine and a workspace to run in.">
      <View style={{ gap: theme.space.md, paddingBottom: theme.space.md }}>
        {machines.status === "loading" && machines.data === undefined ? (
          <LoadingState label="Reading your machines…" />
        ) : machines.status === "error" && machines.data === undefined ? (
          <ErrorState message={machines.error ?? "The control plane could not be reached"} onRetry={machines.reload} />
        ) : (
          <>
            <MachineStrip
              machines={machines.data ?? []}
              presence={remote.presence}
              selectedID={selected}
              onSelect={(next) => {
                setMachineID(next)
                setWorkspaceID(undefined)
              }}
            />
            {selected === undefined ? (
              <EmptyState title="No machine to run on" body="Pair a machine first; a session runs where Supercode runs." />
            ) : spaces.status === "loading" && spaces.data === undefined ? (
              <LoadingState label="Reading workspaces…" />
            ) : spaces.status === "error" && spaces.data === undefined ? (
              <ErrorState message={spaces.error ?? "The machine's workspaces could not be read"} onRetry={spaces.reload} />
            ) : (spaces.data ?? []).length === 0 ? (
              <EmptyState
                title="No workspaces reported"
                body="The machine publishes the directories it has run sessions in. Add a project there and it appears here."
              />
            ) : (
              <View style={{ gap: theme.space.xs, paddingHorizontal: theme.space.sm }}>
                {(spaces.data ?? []).map((workspace) => (
                  <Pressable
                    key={workspace.workspace_id}
                    accessibilityRole="button"
                    accessibilityState={{ selected: workspaceID === workspace.workspace_id }}
                    onPress={() => setWorkspaceID(workspace.workspace_id)}
                    style={{
                      backgroundColor: workspaceID === workspace.workspace_id ? theme.background.raised : theme.background.surface,
                      borderColor: workspaceID === workspace.workspace_id ? theme.border.strong : theme.border.default,
                      borderRadius: theme.radius.sm,
                      borderWidth: 1,
                      gap: theme.space.xs,
                      minHeight: 44,
                      padding: theme.space.md,
                    }}
                  >
                    <Text style={{ color: theme.text.primary, fontSize: theme.type.size.md }}>{workspace.name}</Text>
                    <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }} numberOfLines={1}>
                      {workspace.directory}
                      {workspace.vcs === undefined ? "" : ` · ${workspace.vcs}`}
                    </Text>
                  </Pressable>
                ))}
              </View>
            )}
          </>
        )}

        <View style={{ gap: theme.space.xs, paddingHorizontal: theme.space.lg }}>
          <TextField
            label="First prompt"
            value={prompt}
            onChangeText={setPrompt}
            placeholder="What should the agent work on?"
          />
          {props.initialPrompt === undefined ? null : (
            <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>
              Prefilled from the link that opened this screen.
            </Text>
          )}
        </View>

        <View style={{ paddingHorizontal: theme.space.lg }}>
          <Note tone="warning" title="Starting a session from a client is not available yet">
            The machine's connector does not accept the `session.create` relay method yet, so a session started here
            cannot be created. Everything above is the machine's real workspace index; the workspace id is what will be
            sent when the connector serves it, never a path.
          </Note>
        </View>
      </View>
    </Screen>
  )
}
