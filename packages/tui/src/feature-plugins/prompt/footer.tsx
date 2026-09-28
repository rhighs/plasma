import { Plugin } from "@supercode/plugin/tui"
import { createMemo, createSignal, Match, Show, Switch } from "solid-js"
import { SessionGoal } from "@supercode/schema/session-goal"
import { contextUsage, formatContextUsage } from "../../util/session"
import { Locale } from "../../util/locale"
import { useTerminalDimensions } from "@opentui/solid"
import { stringWidth } from "../../util/string-width"

const money = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
})

export function PromptFooter(props: {
  context: Plugin.Context
  sessionID?: string
  mode: "normal" | "shell"
  showDetails: boolean
}) {
  const dimensions = useTerminalDimensions()
  const [liveHovered, setLiveHovered] = createSignal(false)
  const subagents = createMemo(() => {
    if (!props.sessionID) return 0
    const count = props.context.data.session
      .family(props.sessionID)
      .filter((id) => id !== props.sessionID && props.context.data.session.status(id) === "running").length
    return count ? `${count} subagent${count === 1 ? "" : "s"}` : undefined
  })
  const shells = createMemo(() => {
    if (!props.sessionID) return 0
    const count = props.context.data.shell
      .list(props.context.location)
      .filter((shell) => shell.metadata.sessionID === props.sessionID).length
    return count ? `${count} shell${count === 1 ? "" : "s"}` : undefined
  })
  const status = createMemo(() => {
    if (!props.sessionID) return []
    const session = props.context.data.session.get(props.sessionID)
    if (!session) return []
    const usage = contextUsage(
      props.context.data.session.message.list(props.sessionID),
      props.context.data.location.model.list(session.location),
      session.revert?.messageID,
    )
    const cost = props.context.data.session.cost(props.sessionID)
    return [
      usage ? formatContextUsage(usage.tokens, usage.percent) : undefined,
      cost > 0 ? money.format(cost) : undefined,
    ].filter((item): item is string => Boolean(item))
  })
  const goal = createMemo(() => {
    if (!props.sessionID) return
    const session = props.context.data.session.get(props.sessionID)
    if (!session || session.parentID) return
    return SessionGoal.fromMetadata(session.metadata)
  })
  const live = createMemo(() => Boolean(subagents() || shells()))
  const shortcut = (id: string) => props.context.keymap.shortcuts(id)[0]
  const layout = createMemo(() => {
    const command = shortcut("command.palette.show")
    const width = Math.max(0, dimensions().width - 8)
    const base =
      status().length === 0
        ? { usage: false, shortcuts: dimensions().width >= 44 }
        : promptFooterLayout({ width, usage: status(), shortcuts: command ? [`${command} commands`] : [] })
    const current = goal()
    if (!current) return { ...base, goal: undefined }
    return promptFooterGoal({
      width,
      base,
      goal: current,
      line: [
        live()
          ? [shortcut("session.child.first"), subagents(), subagents() && shells() ? "·" : undefined, shells()]
              .filter(Boolean)
              .join(" ")
          : undefined,
        base.usage ? status().join(" · ") : undefined,
      ].filter((item): item is string => Boolean(item)),
      shortcuts: base.shortcuts && command ? `${command} commands` : undefined,
    })
  })
  const details = createMemo(() =>
    [...(layout().usage ? status() : []), layout().goal].filter((item): item is string => Boolean(item)),
  )

  return (
    <Switch>
      <Match when={props.mode === "normal"}>
        <Switch>
          <Match when={live() || status().length > 0 || layout().goal}>
            <box flexDirection="row" flexShrink={props.showDetails && details().length > 0 ? 0 : 1} minWidth={0}>
              <Show when={live()}>
                <box
                  flexShrink={0}
                  onMouseOver={() => setLiveHovered(true)}
                  onMouseOut={() => setLiveHovered(false)}
                  onMouseUp={() => props.context.keymap.dispatch("session.child.first")}
                >
                  <text
                    fg={liveHovered() ? props.context.theme.text.base : props.context.theme.text.muted}
                    wrapMode="none"
                  >
                    <Show when={shortcut("session.child.first")}>
                      {(value) => <span style={{ fg: props.context.theme.text.base }}>{value()} </span>}
                    </Show>
                    <Show when={subagents()}>{(value) => <>{value()}</>}</Show>
                    <Show when={subagents() && shells()}> · </Show>
                    <Show when={shells()}>{(value) => <>{value()}</>}</Show>
                  </text>
                </box>
              </Show>
              <Show when={props.showDetails && details().length > 0}>
                <text fg={props.context.theme.text.muted} wrapMode="none" flexShrink={0}>
                  <Show when={live()}> · </Show>
                  {details().join(" · ")}
                </text>
              </Show>
            </box>
          </Match>
          <Match when={props.showDetails && layout().shortcuts}>
            <text fg={props.context.theme.text.base} flexShrink={0}>
              {shortcut("permission.mode.toggle")} <span style={{ fg: props.context.theme.text.muted }}>ask/auto</span>
            </text>
          </Match>
        </Switch>
        <Show when={props.showDetails && layout().shortcuts}>
          <text fg={props.context.theme.text.base} wrapMode="none" flexShrink={0}>
            {shortcut("command.palette.show")} <span style={{ fg: props.context.theme.text.muted }}>commands</span>
          </text>
        </Show>
      </Match>
      <Match when={props.mode === "shell"}>
        <text fg={props.context.theme.text.base} flexShrink={0}>
          esc{" "}
          <span style={{ fg: props.context.theme.text.muted }}>
            {dimensions().width < 44 ? "shell" : "exit shell mode"}
          </span>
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

function promptFooterLayout(input: { width: number; usage: string[]; shortcuts: string[] }) {
  const usage = input.usage.join(" · ")
  const shortcuts = input.shortcuts.join(" · ")
  const available = Math.max(0, input.width - Math.min(28, Math.floor(input.width / 2)))
  if (usage && shortcuts && stringWidth(`${usage} · ${shortcuts}`) <= available) {
    return { usage: true, shortcuts: true }
  }
  if (usage && stringWidth(usage) <= available) return { usage: true, shortcuts: false }
  if (!usage && shortcuts && stringWidth(shortcuts) <= available) return { usage: false, shortcuts: true }
  return { usage: false, shortcuts: false }
}

// The goal only fills the room left after usage and cost; it drops the commands hint before it is cut or hidden.
function promptFooterGoal(input: {
  width: number
  base: { usage: boolean; shortcuts: boolean }
  goal: SessionGoal.Info
  line: string[]
  shortcuts?: string
}) {
  const suffix = input.goal.status === "active" ? "" : ` (${input.goal.status})`
  const room =
    Math.max(0, input.width - Math.min(28, Math.floor(input.width / 2))) -
    input.line.reduce((sum, item) => sum + stringWidth(item) + 3, 0) -
    stringWidth(`goal: ${suffix}`)
  if (input.shortcuts && stringWidth(input.goal.text) <= room - stringWidth(input.shortcuts) - 3) {
    return { ...input.base, goal: `goal: ${input.goal.text}${suffix}` }
  }
  if (room < 6) return { ...input.base, goal: undefined }
  return { ...input.base, shortcuts: false, goal: `goal: ${Locale.truncateWidth(input.goal.text, room)}${suffix}` }
}
