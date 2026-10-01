/** @jsxImportSource @opentui/solid */
import type { ChannelPost, ChannelSummary, MailboxInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import type { InputRenderable, ScrollBoxRenderable } from "@opentui/core"
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js"
import { clock, display, fromMessage, fromPost, hue, pairKey, pairs, segments, thread } from "../../util/conversation"

export const CONVERSATIONS_ROUTE = "conversations"
const HISTORY = 50
const RELOAD_MS = 100
const LIST_WIDTH = 30

type Item =
  | { kind: "channel"; key: string; summary: ChannelSummary }
  | { kind: "direct"; key: string; a: string; b: string; count: number }

type Focus = "list" | "transcript" | "input"

export function ConversationsPage(props: {
  context: Context
  sessionID: string
  channelID?: string
  onBack: () => void
}) {
  const context = props.context
  const theme = context.theme
  const [channels, setChannels] = createSignal<ChannelSummary[]>([])
  const [mail, setMail] = createSignal<{ data: MailboxInfo[]; names: Record<string, string> }>({ data: [], names: {} })
  const [posts, setPosts] = createSignal<ChannelPost[]>([])
  const [selectedKey, setSelectedKey] = createSignal(props.channelID ? `channel:${props.channelID}` : "")
  const [focus, setFocus] = createSignal<Focus>("list")
  let input: InputRenderable | undefined
  let scroll: ScrollBoxRenderable | undefined

  const items = createMemo<Item[]>(() => [
    ...channels().map((summary) => ({ kind: "channel" as const, key: `channel:${summary.channel.id}`, summary })),
    ...pairs(mail().data).map((pair) => ({
      kind: "direct" as const,
      key: `direct:${pair.key}`,
      a: pair.a,
      b: pair.b,
      count: pair.count,
    })),
  ])
  const index = createMemo(() => Math.max(0, items().findIndex((item) => item.key === selectedKey())))
  const selected = createMemo(() => items()[index()])
  const name = (id: string) => display(id, mail().names)
  const color = (label: string) => {
    const palette = theme.categorical
    return label === "you" || palette.length === 0 ? theme.text.base : palette[hue(label, palette.length)]![200]
  }
  const topic = createMemo(() => {
    const item = selected()
    return item?.kind === "channel" ? (item.summary.channel.topic ?? "") : ""
  })
  const title = (item: Item) =>
    item.kind === "channel" ? `#${item.summary.channel.name}` : `${name(item.a)} ↔ ${name(item.b)}`

  const lines = createMemo(() => {
    const item = selected()
    if (!item) return []
    if (item.kind === "channel") return thread(posts().map(fromPost))
    return thread(mail().data.filter((message) => pairKey(message.from, message.to) === item.key.slice("direct:".length)).map(fromMessage))
  })

  const fail = (err: unknown) => context.ui.toast.show({ message: errorText(err), variant: "error" })

  const loadPosts = () => {
    const item = selected()
    if (item?.kind !== "channel") return
    const channelID = item.summary.channel.id
    void context.client.channel
      .read({ sessionID: props.sessionID, channelID, last: HISTORY })
      .then((list) => {
        if (selected()?.key === item.key) setPosts([...list])
      })
      .catch(fail)
    // Viewing a channel reads it; the plain read only moves the cursor when posts are unread.
    if (item.summary.unread > 0)
      void context.client.channel.read({ sessionID: props.sessionID, channelID }).catch(() => {})
  }

  const load = () =>
    Promise.all([
      context.client.channel.list({ sessionID: props.sessionID }),
      context.client.mailbox.tree({ sessionID: props.sessionID }),
    ])
      .then(([list, tree]) => {
        setChannels([...list])
        setMail({ data: [...tree.data], names: { ...tree.names } })
        if (!items().some((item) => item.key === selectedKey())) setSelectedKey(items()[0]?.key ?? "")
        loadPosts()
      })
      .catch(fail)

  let timer: ReturnType<typeof setTimeout> | undefined
  const reload = () => {
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => void load(), RELOAD_MS)
  }

  onMount(() => void load())
  const disposers = [
    context.data.on("channel.posted", reload),
    context.data.on("channel.created", reload),
    context.data.on("channel.updated", reload),
    context.data.on("channel.read", reload),
    context.data.on("mailbox.sent", reload),
    context.data.on("mailbox.read", reload),
  ]
  onCleanup(() => {
    if (timer) clearTimeout(timer)
    disposers.forEach((dispose) => dispose())
  })

  createEffect(
    on(
      () => selected()?.key,
      () => {
        setPosts([])
        loadPosts()
        scroll?.scrollTo(Infinity)
      },
      { defer: true },
    ),
  )

  const move = (step: number) => {
    const list = items()
    if (list.length === 0) return
    setSelectedKey(list[Math.min(list.length - 1, Math.max(0, index() + step))]!.key)
  }
  const page = () => Math.max(1, (scroll?.height ?? 10) - 1)
  const compose = () => {
    if (selected()?.kind !== "channel") return
    setFocus("input")
    setTimeout(() => input?.focus(), 1)
  }
  const leaveInput = () => {
    input?.blur()
    setFocus("transcript")
  }
  const submit = (text: string) => {
    const item = selected()
    if (item?.kind !== "channel" || !text.trim()) return
    if (input) input.value = ""
    void context.client.channel
      .post({ sessionID: props.sessionID, channelID: item.summary.channel.id, text })
      .then(() => loadPosts())
      .catch(fail)
  }

  context.keymap.layer(() => ({
    enabled: () => focus() !== "input",
    commands: [
      {
        bind: "up",
        title: "Previous",
        group: "Conversations",
        run: () => (focus() === "list" ? move(-1) : scroll?.scrollBy(-1)),
      },
      {
        bind: "down",
        title: "Next",
        group: "Conversations",
        run: () => (focus() === "list" ? move(1) : scroll?.scrollBy(1)),
      },
      { bind: "pageup", title: "Page up", group: "Conversations", run: () => scroll?.scrollBy(-page()) },
      { bind: "pagedown", title: "Page down", group: "Conversations", run: () => scroll?.scrollBy(page()) },
      {
        bind: "tab",
        title: "Switch pane",
        group: "Conversations",
        run: () => setFocus(focus() === "list" ? "transcript" : "list"),
      },
      { bind: "return", title: "Post to channel", group: "Conversations", run: compose },
      {
        bind: "escape",
        title: "Back",
        group: "Conversations",
        run: () => (focus() === "transcript" ? setFocus("list") : props.onBack()),
      },
    ],
  }))
  context.keymap.layer(() => ({
    enabled: () => focus() === "input",
    commands: [{ bind: "escape", title: "Stop typing", group: "Conversations", run: leaveInput }],
  }))

  const hint = createMemo(() => {
    if (focus() === "input") return "enter send · esc stop typing"
    const post = selected()?.kind === "channel" ? " · enter post" : ""
    return focus() === "list" ? `↑/↓ select · tab transcript${post} · esc back` : `↑/↓ scroll · tab list${post} · esc list`
  })

  return (
    <box flexGrow={1} paddingLeft={2} paddingRight={2} paddingTop={1} gap={1}>
      <box flexDirection="row" gap={2}>
        <text fg={theme.text.base} flexGrow={1}>
          <b>Conversations</b>
        </text>
        <text fg={theme.text.muted} wrapMode="none">
          {hint()}
        </text>
      </box>
      <box flexDirection="row" flexGrow={1} gap={2} minHeight={0}>
        <box width={LIST_WIDTH} flexShrink={0} gap={1}>
          <Section title="Channels" context={context} focused={focus() === "list"}>
            <Show when={channels().length > 0} fallback={<text fg={theme.text.muted}>none yet</text>}>
              <For each={items().filter((item) => item.kind === "channel")}>
                {(item) => (
                  <Row
                    context={context}
                    active={item.key === selectedKey()}
                    label={title(item)}
                    badge={
                      item.kind === "channel" && item.summary.unread > 0
                        ? `${item.summary.unread}${item.summary.mentions > 0 ? ` @${item.summary.mentions}` : ""}`
                        : ""
                    }
                    onSelect={() => setSelectedKey(item.key)}
                  />
                )}
              </For>
            </Show>
          </Section>
          <Section title="Direct" context={context} focused={focus() === "list"}>
            <Show
              when={items().some((item) => item.kind === "direct")}
              fallback={<text fg={theme.text.muted}>no messages yet</text>}
            >
              <For each={items().filter((item) => item.kind === "direct")}>
                {(item) => (
                  <Row
                    context={context}
                    active={item.key === selectedKey()}
                    label={title(item)}
                    badge={item.kind === "direct" ? String(item.count) : ""}
                    onSelect={() => setSelectedKey(item.key)}
                  />
                )}
              </For>
            </Show>
          </Section>
        </box>
        <box flexGrow={1} minWidth={0} gap={1}>
          <Show when={selected()} fallback={<text fg={theme.text.muted}>No conversations in this session yet.</text>}>
            {(item) => (
              <text fg={theme.text.base} wrapMode="none" truncate>
                <b>{title(item())}</b>
                <Show when={topic()}>
                  <span style={{ fg: theme.text.muted }}> · {topic()}</span>
                </Show>
                <Show when={item().kind === "direct"}>
                  <span style={{ fg: theme.text.muted }}> · read only</span>
                </Show>
              </text>
            )}
          </Show>
          <scrollbox
            ref={(value: ScrollBoxRenderable) => {
              scroll = value
            }}
            flexGrow={1}
            minHeight={0}
            stickyScroll
            stickyStart="bottom"
            scrollbarOptions={{ visible: false }}
          >
            <Show when={lines().length > 0} fallback={<text fg={theme.text.muted}>Nothing said here yet.</text>}>
              <For each={lines()}>
                {(line) => (
                  <box flexDirection="row" paddingLeft={line.depth * 2} minWidth={0}>
                    <text fg={theme.text.base} wrapMode="word" flexGrow={1} minWidth={0}>
                      <span style={{ fg: theme.text.muted }}>
                        {line.depth > 0 ? "↳ " : ""}
                        {clock(line.time)}{" "}
                      </span>
                      <span style={{ fg: color(name(line.from)) }}>{name(line.from)}</span>
                      <Show when={line.tag}>{(tag) => <span style={{ fg: theme.text.muted }}> [{tag()}]</span>}</Show>
                      <span style={{ fg: theme.text.muted }}>: </span>
                      <For each={segments(line.text, mail().names)}>
                        {(part) =>
                          part.mention ? (
                            <span style={{ fg: color(part.mention) }}>
                              <b>{part.text}</b>
                            </span>
                          ) : (
                            part.text
                          )
                        }
                      </For>
                    </text>
                  </box>
                )}
              </For>
            </Show>
          </scrollbox>
          <Show when={selected()?.kind === "channel" && focus() === "input"}>
            <input
              ref={(value: InputRenderable) => {
                input = value
              }}
              onSubmit={() => submit(input?.value ?? "")}
              placeholder="Post as you (@name wakes an agent)"
              placeholderColor={theme.text.muted}
              textColor={theme.text.formfield.base}
              focusedTextColor={theme.text.formfield.base}
              cursorColor={theme.text.formfield.base}
            />
          </Show>
        </box>
      </box>
    </box>
  )
}

function Section(props: { context: Context; title: string; focused: boolean; children: JSX.Element }) {
  const theme = props.context.theme
  return (
    <box>
      <text fg={props.focused ? theme.text.base : theme.text.muted}>
        <b>{props.title}</b>
      </text>
      {props.children}
    </box>
  )
}

function Row(props: { context: Context; active: boolean; label: string; badge: string; onSelect: () => void }) {
  const theme = props.context.theme
  return (
    <box flexDirection="row" gap={1} minWidth={0} onMouseUp={props.onSelect}>
      <text fg={theme.text.formfield.selected} flexShrink={0}>
        {props.active ? "›" : " "}
      </text>
      <text fg={props.active ? theme.text.base : theme.text.muted} wrapMode="none" truncate flexGrow={1} minWidth={0}>
        {props.label}
      </text>
      <Show when={props.badge}>
        <text fg={theme.text.base} wrapMode="none" flexShrink={0}>
          {props.badge}
        </text>
      </Show>
    </box>
  )
}

function errorText(err: unknown) {
  if (err && typeof err === "object" && "message" in err && typeof err.message === "string") return err.message
  return String(err)
}
