/** @jsxImportSource @opentui/solid */
import type { ChannelSummary } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js"

export function ChannelList(props: { context: Context; sessionID: string; onOpen: (channelID: string) => void }) {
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
    props.context.data.on("channel.updated", load),
    props.context.data.on("channel.deleted", load),
    props.context.data.on("channel.read", load),
  ]
  onCleanup(() => disposers.forEach((dispose) => dispose()))

  return (
    <Show when={list().length > 0}>
      <box>
        <text fg={theme.text.base}>
          <b>Channels</b>
        </text>
        <For each={list()}>
          {(item) => (
            <box flexDirection="row" gap={1} minWidth={0} onMouseUp={() => props.onOpen(item.channel.id)}>
              <text
                fg={item.unread > 0 ? theme.text.base : theme.text.muted}
                wrapMode="none"
                truncate
                flexGrow={1}
                minWidth={0}
              >
                #{item.channel.name}
              </text>
              <Show when={item.unread > 0}>
                <text fg={theme.text.base} wrapMode="none" flexShrink={0}>
                  {item.unread}
                  {item.mentions > 0 ? ` @${item.mentions}` : ""}
                </text>
              </Show>
            </box>
          )}
        </For>
      </box>
    </Show>
  )
}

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
