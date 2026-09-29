import { Plugin } from "@supercode/plugin/tui"
import { createMemo, Match, Show, Switch } from "solid-js"
import { SessionGoal } from "@supercode/schema/session-goal"
import { Locale } from "../../util/locale"
import { useTerminalDimensions } from "@opentui/solid"

export function PromptFooter(props: {
  context: Plugin.Context
  sessionID?: string
  mode: "normal" | "shell"
  showDetails: boolean
}) {
  const dimensions = useTerminalDimensions()
  const theme = () => props.context.theme
  const goal = createMemo(() => {
    if (!props.sessionID || !props.showDetails) return
    const session = props.context.data.session.get(props.sessionID)
    if (!session || session.parentID) return
    const info = SessionGoal.fromMetadata(session.metadata)
    if (!info) return
    const suffix = info.status === "active" ? "" : ` (${info.status})`
    const room = Math.floor(dimensions().width * 0.4) - `goal: ${suffix}`.length
    if (room < 6) return
    return `goal: ${Locale.truncateWidth(info.text, room)}${suffix}`
  })

  return (
    <Switch>
      <Match when={props.mode === "normal"}>
        <box flexDirection="row" flexShrink={0}>
          <Show when={goal()}>
            {(val) => (
              <text fg={theme().text.muted} wrapMode="none">
                {val()}
                <span style={{ fg: theme().border.base }}>{" │ "}</span>
              </text>
            )}
          </Show>
          <text fg={theme().hue.accent[500]} wrapMode="none">
            ◆ auto
          </text>
        </box>
      </Match>
      <Match when={props.mode === "shell"}>
        <text fg={theme().text.base} flexShrink={0}>
          esc <span style={{ fg: theme().text.muted }}>{dimensions().width < 44 ? "shell" : "exit shell mode"}</span>
        </text>
      </Match>
    </Switch>
  )
}

export default Plugin.define({
  id: "supercode.prompt.footer",
  setup(context) {
    context.ui.slot({
      append: "prompt.footer",
      render: (props) => (
        <PromptFooter context={context} sessionID={props.sessionID} mode={props.mode} showDetails={props.showDetails} />
      ),
    })
  },
})
