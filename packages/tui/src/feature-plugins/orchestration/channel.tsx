/** @jsxImportSource @opentui/solid */
import type { ChannelSummary } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { createMemo, createSignal, onCleanup, onMount, Show } from "solid-js"

/** One muted line above the composer while channels in the tree hold posts the user has not seen. */
export function UnreadHint(props: { context: Context; sessionID: string; onOpen: () => void }) {
  const theme = props.context.theme
  const [list, setList] = createSignal<ChannelSummary[]>([])
  const load = () =>
    void props.context.client.channel
      .list({ sessionID: props.sessionID })
      .then((items) => setList([...items]))
      .catch(() => {})
  onMount(load)
  const disposers = [
    props.context.data.on("channel.posted", load),
    props.context.data.on("channel.created", load),
    props.context.data.on("channel.deleted", load),
    props.context.data.on("channel.read", load),
  ]
  onCleanup(() => disposers.forEach((dispose) => dispose()))
  const unread = createMemo(() => list().filter((item) => item.unread > 0))
  const key = () => props.context.keymap.shortcuts("conversations.open")[0] ?? "/convo"
  return (
    <Show when={unread().length > 0}>
      <text fg={theme.text.muted} wrapMode="none" truncate onMouseUp={props.onOpen}>
        {unread()
          .map((item) => `#${item.channel.name} ${item.unread}${item.mentions > 0 ? ` @${item.mentions}` : ""}`)
          .join(" · ")}
        {" unread · "}
        <span style={{ fg: theme.text.base }}>{key()}</span>
        {" conversations"}
      </text>
    </Show>
  )
}
