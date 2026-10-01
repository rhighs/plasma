/** @jsxImportSource @opentui/solid */
import type { ChannelPost, ChannelSummary } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import type { InputRenderable } from "@opentui/core"
import { createSignal, For, onCleanup, onMount, Show } from "solid-js"

export const CHANNEL_ROUTE = "channel"
const HISTORY = 50

export function sender(context: Context, from: string) {
  if (from === "user") return "you"
  return context.data.session.get(from)?.title ?? from.slice(-6)
}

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
              <text fg={item.unread > 0 ? theme.text.base : theme.text.muted} wrapMode="none" truncate flexGrow={1} minWidth={0}>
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

export function ChannelPage(props: { context: Context; sessionID: string; channelID: string; onBack: () => void }) {
  const context = props.context
  const theme = context.theme
  const [posts, setPosts] = createSignal<ChannelPost[]>([])
  const [name, setName] = createSignal("")
  let input: InputRenderable | undefined

  const load = () =>
    void context.client.channel
      .read({ sessionID: props.sessionID, channelID: props.channelID, last: HISTORY })
      .then((items) => setPosts([...items]))
      .catch((err: unknown) => context.ui.toast.show({ message: errorText(err), variant: "error" }))
  const submit = (text: string) => {
    if (!text.trim()) return
    if (input) input.value = ""
    void context.client.channel
      .post({ sessionID: props.sessionID, channelID: props.channelID, text })
      .then(load)
      .catch((err: unknown) => context.ui.toast.show({ message: errorText(err), variant: "error" }))
  }

  onMount(() => {
    load()
    void context.client.channel
      .list({ sessionID: props.sessionID })
      .then((items) => setName(items.find((item) => item.channel.id === props.channelID)?.channel.name ?? ""))
      .catch(() => {})
    setTimeout(() => input?.focus(), 1)
  })
  const dispose = context.data.on("channel.posted", (event) => {
    if (event.data.channel.id === props.channelID) load()
  })
  onCleanup(dispose)

  context.keymap.layer(() => ({
    commands: [{ bind: "escape", title: "Back", group: "Channel", run: () => props.onBack() }],
  }))

  return (
    <box flexGrow={1} paddingLeft={2} paddingRight={2} paddingTop={1} gap={1}>
      <text fg={theme.text.base}>
        <b>#{name()}</b>
        <span style={{ fg: theme.text.muted }}> · esc back</span>
      </text>
      <box flexGrow={1} justifyContent="flex-end">
        <Show when={posts().length > 0} fallback={<text fg={theme.text.muted}>No posts yet.</text>}>
          <For each={posts()}>
            {(post) => (
              <text fg={theme.text.base} wrapMode="word">
                <span style={{ fg: theme.text.muted }}>{sender(context, post.from)}: </span>
                {post.text}
              </text>
            )}
          </For>
        </Show>
      </box>
      <input
        ref={(value: InputRenderable) => {
          input = value
        }}
        onSubmit={() => submit(input?.value ?? "")}
        placeholder="Post to the channel (@name wakes an agent)"
        placeholderColor={theme.text.muted}
        textColor={theme.text.formfield.base}
        focusedTextColor={theme.text.formfield.base}
        cursorColor={theme.text.formfield.base}
      />
    </box>
  )
}

function errorText(err: unknown) {
  if (err && typeof err === "object" && "message" in err && typeof err.message === "string") return err.message
  return String(err)
}
