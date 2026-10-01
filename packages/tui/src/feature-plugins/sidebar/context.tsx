import { Plugin } from "@supercode/plugin/tui"
import { createMemo, Show } from "solid-js"
import { contextUsage } from "../../util/session"

const money = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
})

export function SidebarContext(props: { context: Plugin.Context; sessionID: string }) {
  const theme = props.context.theme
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
        ? [
            `${value.tokens.toLocaleString()} tokens`,
            ...(value.percent === undefined ? [] : [`${value.percent}% used`]),
          ]
        : []),
      ...(spent > 0 ? [`${money.format(spent)} spent`] : []),
    ].join(" · ")
  })

  return (
    <Show when={state() || cost() > 0}>
      <box>
        <text fg={theme.text.muted}>context</text>
        <text fg={theme.text.base}>{summary()}</text>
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
