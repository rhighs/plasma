import { Plugin } from "@supercode/plugin/tui"
import { createMemo, Show } from "solid-js"
import { useTerminalDimensions } from "@opentui/solid"
import { FilePath } from "../../ui/file-path"
import { useWorkingDirectoryActions } from "../../ui/working-directory-actions"
import { usePromptMove } from "../../component/prompt/move"
import { hasConnectedProvider } from "../../util/connected-provider"

export function SidebarOnboarding(props: { context: Plugin.Context; sessionID: string }) {
  const dimensions = useTerminalDimensions()
  const [onboarding, updateOnboarding] = props.context.storage.store("getting-started", {
    initial: { dismissed: false },
  })
  const session = createMemo(() => props.context.data.session.get(props.sessionID))
  const integrations = createMemo(() =>
    props.context.data.location.integration.list(session()?.location ?? props.context.location),
  )
  const showOnboarding = createMemo(() => {
    if (dimensions().height < 22) return false
    const list = integrations()
    if (!list) return false
    const location = session()?.location ?? props.context.location
    return !onboarding.dismissed && !hasConnectedProvider(list, props.context.data.location.model.list(location) ?? [])
  })

  return (
    <Show when={showOnboarding()}>
      <box id="sidebar.footer.getting-started" gap={0}>
        <box flexDirection="row" justifyContent="space-between">
          <text fg={props.context.theme.text.muted}>setup</text>
          <text
            id="sidebar.footer.getting-started.dismiss"
            fg={props.context.theme.text.action.secondary.base}
            onMouseUp={() => {
              void updateOnboarding((draft) => {
                draft.dismissed = true
              }).catch((error) => console.error("Failed to dismiss sidebar onboarding", error))
            }}
          >
            ×
          </text>
        </box>
        <text fg={props.context.theme.text.muted}>no provider connected</text>
        <box
          id="sidebar.footer.getting-started.connect"
          flexDirection="row"
          onMouseUp={() => props.context.keymap.dispatch("provider.connect")}
        >
          <text fg={props.context.theme.text.action.primary.base}>/connect</text>
          <text fg={props.context.theme.text.muted}> connect provider</text>
        </box>
      </box>
    </Show>
  )
}

function SidebarFooter(props: { context: Plugin.Context; sessionID: string }) {
  const session = createMemo(() => props.context.data.session.get(props.sessionID))
  const move = usePromptMove({
    projectID: () => session()?.projectID,
    sessionID: () => props.sessionID,
  })
  const actions = useWorkingDirectoryActions({
    directory: () => props.context.location?.directory,
    onMove: () => void move.open(),
  })
  const directory = createMemo(() => {
    if (!props.context.location) return undefined
    const value = props.context.ui.format.path(props.context.location.directory)
    const branch = props.context.data.location.vcs.info(props.context.location)?.branch.current
    return branch ? `${value}:${branch}` : value
  })
  return (
    <box gap={1}>
      <SidebarOnboarding context={props.context} sessionID={props.sessionID} />
      <Show when={directory()}>
        {(value) => (
          <box
            id="sidebar.footer.location"
            onMouseOver={actions.onMouseOver}
            onMouseOut={actions.onMouseOut}
            onMouseUp={actions.onMouseUp}
          >
            <FilePath
              value={value()}
              maxWidth={38}
              fg={
                actions.hovered()
                  ? props.context.theme.text.action.secondary.hovered
                  : props.context.theme.text.action.secondary.base
              }
            />
          </box>
        )}
      </Show>
    </box>
  )
}

export default Plugin.define({
  id: "supercode.sidebar.footer",
  setup(context) {
    // Append keeps the path open to additive plugin claims; an external
    // replace still takes the boundary over.
    context.ui.slot({
      append: "sidebar.footer",
      render: (props) => <SidebarFooter context={context} sessionID={props.sessionID} />,
    })
  },
})
