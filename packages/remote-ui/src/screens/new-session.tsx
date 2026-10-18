import { useState } from "react"
import { Pressable, Text, View } from "react-native"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { EmptyState, ErrorState, LoadingState, MachineStrip, Note, Screen, TextField } from "../components/index.js"
import { useMachines, useWorkspaces } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * Starting a session, framed as the reference frames an empty session: a hero
 * question over the composer, centred, with the target stated above it.
 *
 * The reference puts that hero inside a pane whose composer is already live,
 * and its shell (rail, sidebar, pane) is what makes "in <project>" the only
 * context a user has to pick. A phone has no such shell, so this route states
 * all three things the machine needs — where it runs, in which workspace, and
 * what to do — as one column, and the hero question names the machine once one
 * is picked. The arcade-grid backdrop and the dock animation are canvas and
 * layout effects that do not cross; the framing they carry is what does.
 *
 * A workspace is a location the machine can run in, addressed by an opaque id;
 * the client never sends a path. The prompt may be prefilled from the link that
 * opened this route (`prompt`, `machine`), which is how a URL starts work rather
 * than only opening a screen.
 */
export interface NewSessionScreenProps {
  readonly initialMachineID?: string
  readonly initialPrompt?: string
  readonly onOpenSettings?: () => void
}

/** The hero's question, with the target named once there is one. */
export function newSessionHero(machineName: string | undefined): string {
  return machineName === undefined ? "What should we work on?" : `What should we work on in ${machineName}?`
}

/** The word for a workspace's kind, from the machine's own report. */
export function workspaceKindLabel(kind: RemoteFrame.Workspace["kind"]): string {
  if (kind === "project") return "project"
  if (kind === "worktree") return "worktree"
  return "directory"
}

export function NewSessionScreen(props: NewSessionScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const machines = useMachines()
  const [machineID, setMachineID] = useState(props.initialMachineID)
  const [workspaceID, setWorkspaceID] = useState<string | undefined>(undefined)
  const [prompt, setPrompt] = useState(props.initialPrompt ?? "")
  const selected = machineID ?? machines.data?.[0]?.id
  const spaces = useWorkspaces(selected)
  const selectedMachine = (machines.data ?? []).find((machine) => machine.id === selected)
  const status = selected === undefined ? undefined : (remote.presence[selected] ?? selectedMachine?.status)
  const selectedWorkspace = (spaces.data ?? []).find((workspace) => workspace.workspace_id === workspaceID)
  // Words, not a count: the person writing this prompt is about to leave the
  // screen, and "120 characters" says less than "a first instruction".
  const instruction = prompt.trim() === "" ? "No first instruction yet" : "First instruction ready"

  return (
    <Screen title="New session" subtitle="Pick where it runs, then say what to work on.">
      <View style={{ alignSelf: "center", gap: theme.space.xl, maxWidth: 560, padding: theme.space.lg, width: "100%" }}>
        {machines.status === "loading" && machines.data === undefined ? (
          <LoadingState label="Reading your machines…" />
        ) : machines.status === "error" && machines.data === undefined ? (
          <ErrorState message={machines.error ?? "The control plane could not be reached"} onRetry={machines.reload} />
        ) : (
          <>
            <View style={{ gap: theme.space.sm }}>
              <Text
                accessibilityRole="header"
                style={{
                  color: theme.text.primary,
                  fontSize: theme.type.size.heading,
                  fontWeight: theme.type.weight.semibold,
                }}
              >
                {newSessionHero(selectedMachine?.name)}
              </Text>
              <Text
                style={{
                  color: theme.text.secondary,
                  fontSize: theme.type.size.md,
                  lineHeight: theme.type.size.md * theme.type.lineHeight.normal,
                }}
              >
                A session runs inside the machine's own Supercode, with that machine's permissions and files.
              </Text>
            </View>

            <View style={{ gap: theme.space.xs }}>
              <TextField
                label="First instruction"
                value={prompt}
                onChangeText={setPrompt}
                placeholder="Fix the failing test in the parser, then summarise the change"
              />
              {props.initialPrompt === undefined ? null : (
                <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
                  Prefilled from the link that opened this screen.
                </Text>
              )}
            </View>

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
              <EmptyState
                title="No machine to run on"
                body="Pair a machine first; a session runs where Supercode runs, never in this client."
                action={
                  props.onOpenSettings === undefined
                    ? undefined
                    : { label: "Open settings", onPress: props.onOpenSettings }
                }
              />
            ) : status === "offline" ? (
              <Note tone="warning" title="This machine is offline">
                {selectedMachine?.name ?? selected} is not connected right now. A session can be started only while the
                machine is reachable, because this client asks that machine to create it.
              </Note>
            ) : status !== "online" ? (
              <Note tone="warning" title="This machine is no longer paired">
                A key this account no longer holds cannot start work. Pair the machine again to use it.
              </Note>
            ) : null}

            {selected === undefined ? null : spaces.status === "loading" && spaces.data === undefined ? (
              <LoadingState label="Reading workspaces…" />
            ) : spaces.status === "error" && spaces.data === undefined ? (
              <ErrorState
                message={spaces.error ?? "The machine's workspaces could not be read"}
                onRetry={spaces.reload}
              />
            ) : (spaces.data ?? []).length === 0 ? (
              <EmptyState
                title="No workspaces reported"
                body="The machine publishes the directories it has run sessions in. Run Supercode in a project there and it appears here."
              />
            ) : (
              <View style={{ gap: theme.space.sm }}>
                <Text
                  style={{
                    color: theme.text.secondary,
                    fontSize: theme.type.size.sm,
                    fontWeight: theme.type.weight.semibold,
                  }}
                >
                  Where it runs
                </Text>
                {(spaces.data ?? []).map((workspace) => (
                  <WorkspaceCard
                    key={workspace.workspace_id}
                    workspace={workspace}
                    selected={workspaceID === workspace.workspace_id}
                    onPress={() => setWorkspaceID(workspace.workspace_id)}
                  />
                ))}
              </View>
            )}

            <Note tone="warning" title="Starting a session from a client is not available yet">
              The machine's connector does not accept the `session.create` relay method yet, so nothing can be created
              from here. Everything above is the machine's real workspace index; the workspace id is what will be sent
              when the connector serves it, never a path. {instruction}
              {selectedWorkspace === undefined ? "" : ` Target: ${selectedWorkspace.name}.`}
            </Note>
          </>
        )}
      </View>
    </Screen>
  )
}

/**
 * One workspace, at the touch floor: the reference's picker rows are the same
 * shape — a name, the detail line under it, and the chosen one marked by fill
 * and a check rather than by colour alone.
 */
function WorkspaceCard(props: {
  readonly workspace: RemoteFrame.Workspace
  readonly selected: boolean
  readonly onPress: () => void
}) {
  const theme = useTheme()
  const detail = [props.workspace.directory, workspaceKindLabel(props.workspace.kind), props.workspace.vcs]
    .filter((part) => part !== undefined)
    .join(" · ")
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${props.workspace.name}, ${detail}`}
      accessibilityState={{ selected: props.selected }}
      onPress={props.onPress}
      style={({ pressed }) => ({
        backgroundColor: props.selected
          ? theme.selection.default
          : pressed
            ? theme.selection.hover
            : theme.background.surface,
        borderColor: props.selected ? theme.border.strong : theme.border.subtle,
        borderRadius: theme.radius.md,
        borderWidth: 1,
        gap: theme.space.xxs,
        minHeight: 44,
        padding: theme.space.md,
      })}
    >
      <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm }}>
        <Text numberOfLines={1} style={{ color: theme.text.primary, flex: 1, fontSize: theme.type.size.lg }}>
          {props.workspace.name}
        </Text>
        {props.selected ? (
          <Text
            accessibilityElementsHidden
            importantForAccessibility="no"
            style={{ color: theme.formfield.selected, fontSize: theme.type.size.md }}
          >
            ✓
          </Text>
        ) : null}
      </View>
      <Text numberOfLines={1} style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
        {detail}
      </Text>
    </Pressable>
  )
}
