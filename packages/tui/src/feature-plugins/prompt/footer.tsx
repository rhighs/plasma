import { Plugin } from "@supercode/plugin/tui"
import { createMemo, Match, Show, Switch } from "solid-js"
import { SessionGoal } from "@supercode/schema/session-goal"
import { Locale } from "../../util/locale"
import { goalRun } from "../../util/goal"
import { clock } from "../../component/progress/format"
import { useNow } from "../../component/progress/pulse"
import { useTerminalDimensions } from "@opentui/solid"

export function PromptFooter(props: {
  context: Plugin.Context
  sessionID?: string
  mode: "normal" | "shell"
  showDetails: boolean
}) {
  const dimensions = useTerminalDimensions()
  const theme = () => props.context.theme
  const info = createMemo(() => {
    if (!props.sessionID || !props.showDetails) return
    const session = props.context.data.session.get(props.sessionID)
    if (!session || session.parentID) return
    return SessionGoal.fromMetadata(session.metadata)
  })
  const now = useNow(() => info()?.status === "active")
  const ultracode = createMemo(() => {
    if (!props.sessionID || !props.showDetails) return false
    const session = props.context.data.session.get(props.sessionID)
    return session?.parentID ? false : session?.metadata?.ultracode === true
  })
  const goal = createMemo(() => {
    const value = info()
    if (!value) return
    const active = value.status === "active"
    const run = goalRun(props.context.data.session.message.list(props.sessionID!))
    // Active goals read like Claude Code's indicator: a marker, the condition, and how long it has been running.
    const marker = active ? "◎ " : ""
    const suffix = active
      ? run.startedAt === undefined
        ? ""
        : ` · ${clock(now() - run.startedAt)}`
      : ` (${value.status})`
    const room = Math.floor(dimensions().width * 0.4) - `goal: ${suffix}`.length - marker.length
    if (room < 6) return
    return `${marker}goal: ${Locale.truncateWidth(value.text, room)}${suffix}`
  })

  return (
    <Switch>
      <Match when={props.mode === "normal"}>
        <box flexDirection="row" flexShrink={0}>
          <Show when={ultracode()}>
            <text fg={theme().text.action.secondary.base} wrapMode="none">
              ultracode
              <span style={{ fg: theme().border.base }}>{" │ "}</span>
            </text>
          </Show>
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
