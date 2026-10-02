import { Plugin } from "@supercode/plugin/tui"
import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, Show } from "solid-js"
import { resolveSparklineRamp, sparkline } from "../../component/progress/sparkline"
import { useConfig } from "../../config"
import { SESSION_SIDEBAR_WIDTH, sheetGutter } from "../../ui/layout"
import { contextUsage } from "../../util/session"
import { stringWidth } from "../../util/string-width"

const money = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
})

// Sidebar chrome: the left border, horizontal padding, and the slot's right padding.
const CONTENT_WIDTH = SESSION_SIDEBAR_WIDTH - 2 * sheetGutter(SESSION_SIDEBAR_WIDTH) - 2
const CHART_BREAKPOINT = 120

export function SidebarContext(props: { context: Plugin.Context; sessionID: string }) {
  const theme = props.context.theme
  const config = useConfig().data
  const dimensions = useTerminalDimensions()
  const msg = createMemo(() => props.context.data.session.message.list(props.sessionID))
  const session = createMemo(() => props.context.data.session.get(props.sessionID))
  const cost = createMemo(() => props.context.data.session.cost(props.sessionID))

  const state = createMemo(() =>
    contextUsage(msg(), props.context.data.location.model.list(session()?.location), session()?.revert?.messageID),
  )
  const summary = createMemo(() => {
    const value = state()
    const spent = cost()
    return [
      ...(value
        ? [`${value.tokens.toLocaleString()} tokens`, ...(value.percent === undefined ? [] : [`${value.percent}% used`])]
        : []),
      ...(spent > 0 ? [`${money.format(spent)} spent`] : []),
    ].join(" · ")
  })
  const title = createMemo(() => {
    const spent = cost()
    return spent > 0 ? `context · ${money.format(spent)} spent` : "context"
  })
  const chart = createMemo(() => {
    const value = state()
    if (!value || dimensions().width < CHART_BREAKPOINT) return undefined
    const label = value.percent === undefined ? value.tokens.toLocaleString() : `${value.percent}%`
    const ramp = resolveSparklineRamp(props.context.renderer.widthMethod, config.session.sparkline)
    return { glyphs: sparkline(value.series, { width: CONTENT_WIDTH - 1 - stringWidth(label), ramp }), label }
  })

  return (
    <Show when={state() || cost() > 0}>
      <box>
        <text fg={theme.text.muted}>{chart() ? title() : "context"}</text>
        <text fg={theme.text.base}>
          {chart() ? `${chart()!.glyphs} ${chart()!.label}` : summary()}
        </text>
      </box>
    </Show>
  )
}

export default Plugin.define({
  id: "supercode.sidebar.context",
  setup(context) {
    context.ui.slot({
      append: "sidebar.content",
      render: (props) => <SidebarContext context={context} sessionID={props.sessionID} />,
    })
  },
})
