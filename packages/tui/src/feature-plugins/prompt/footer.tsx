import { Plugin } from "@supercode/plugin/tui"
import { createMemo, createSignal, Match, Show, Switch } from "solid-js"
import { SessionGoal } from "@supercode/schema/session-goal"
import { Locale } from "../../util/locale"
import { useTerminalDimensions } from "@opentui/solid"
import { stringWidth } from "../../util/string-width"

function plural(n: number, word: string) {
  return `${n} ${word}${n === 1 ? "" : "s"}`
}

export function PromptFooter(props: {
  context: Plugin.Context
  sessionID?: string
  mode: "normal" | "shell"
  showDetails: boolean
}) {
  const dimensions = useTerminalDimensions()
  const theme = () => props.context.theme
  const [hovered, setHovered] = createSignal(false)
  const agents = createMemo(() => {
    const id = props.sessionID
    if (!id) return 0
    const session = props.context.data.session
    return session.family(id).filter((item) => item !== id && session.status(item) === "running").length
  })
  const shells = createMemo(() => {
    if (!props.sessionID) return 0
    return props.context.data.shell
      .list(props.context.location)
      .filter((shell) => shell.metadata.sessionID === props.sessionID).length
  })
  const palette = createMemo(() => (props.showDetails ? props.context.keymap.shortcuts("command.palette.show")[0] : undefined))
  const goal = createMemo(() => {
    if (!props.sessionID || !props.showDetails) return
    const session = props.context.data.session.get(props.sessionID)
    if (!session || session.parentID) return
    const info = SessionGoal.fromMetadata(session.metadata)
    if (!info) return
    const suffix = info.status === "active" ? "" : ` (${info.status})`
    const rest = [
      "◆ auto",
      agents() ? plural(agents(), "agent") : undefined,
      shells() ? plural(shells(), "shell") : undefined,
      palette(),
    ].filter(Boolean)
    const room =
      Math.floor(dimensions().width * 0.6) -
      stringWidth(rest.join(" · ")) -
      stringWidth(`goal: ${suffix} · `)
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
                {val()} ·{" "}
              </text>
            )}
          </Show>
          <text fg={theme().hue.accent[500]} wrapMode="none">
            ◆ auto
          </text>
          <Show when={agents()}>
            {(n) => (
              <text
                fg={hovered() ? theme().text.base : theme().text.muted}
                wrapMode="none"
                onMouseOver={() => setHovered(true)}
                onMouseOut={() => setHovered(false)}
                onMouseUp={() => props.context.keymap.dispatch("session.child.first")}
              >
                {" · "}
                {plural(n(), "agent")}
              </text>
            )}
          </Show>
          <Show when={shells()}>
            {(n) => (
              <text fg={theme().text.muted} wrapMode="none">
                {" · "}
                {plural(n(), "shell")}
              </text>
            )}
          </Show>
          <Show when={palette()}>
            {(key) => (
              <text fg={theme().text.muted} wrapMode="none">
                {" · "}
                {key()}
              </text>
            )}
          </Show>
        </box>
      </Match>
      <Match when={props.mode === "shell"}>
        <text fg={theme().text.base} flexShrink={0}>
          esc{" "}
          <span style={{ fg: theme().text.muted }}>{dimensions().width < 44 ? "shell" : "exit shell mode"}</span>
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
