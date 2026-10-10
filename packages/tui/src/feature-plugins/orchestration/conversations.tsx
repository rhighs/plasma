/** @jsxImportSource @opentui/solid */
import type { ChannelPost, ChannelSummary, MailboxInfo } from "@supercode/client"
import type { Context } from "@supercode/plugin/tui/context"
import { TuiRoutes } from "@supercode/plugin/tui"
import type { InputRenderable, ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js"
import {
  clock,
  display,
  excerpt,
  fromMessage,
  fromPost,
  hue,
  pairKey,
  pairs,
  segments,
  thread,
  typingMembers,
  type Line,
} from "../../util/conversation"

export const CONVERSATIONS_ROUTE = TuiRoutes.conversations
const HISTORY = 50
const RELOAD_MS = 100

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
  const [members, setMembers] = createSignal<readonly string[]>([])
  const [selectedKey, setSelectedKey] = createSignal(props.channelID ? `channel:${props.channelID}` : "")
  const [focus, setFocus] = createSignal<Focus>("list")
  const [confirming, setConfirming] = createSignal(false)
  const [unseen, setUnseen] = createSignal(0)
  const dimensions = useTerminalDimensions()
  const listWidth = createMemo(() => Math.max(18, Math.min(30, Math.floor(dimensions().width / 4))))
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
  const index = createMemo(() =>
    Math.max(
      0,
      items().findIndex((item) => item.key === selectedKey()),
    ),
  )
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
  /** Members with a turn in flight, so the channel shows someone is writing instead of looking idle. */
  const typing = createMemo(() =>
    typingMembers(members(), mail().names, (id) => context.data.session.status(id), props.sessionID),
  )

  // Reloads rebuild every entry; reusing unchanged lines keeps rendered rows, and so the scroll position, intact.
  const known = new Map<string, Line>()
  const lines = createMemo(() => {
    const item = selected()
    if (!item) return []
    const fresh =
      item.kind === "channel"
        ? thread(posts().map(fromPost))
        : thread(
            mail()
              .data.filter((message) => pairKey(message.from, message.to) === item.key.slice("direct:".length))
              .map(fromMessage),
          )
    return fresh.map((line) => {
      const prev = known.get(line.id)
      if (prev && prev.text === line.text && prev.reply === line.reply && prev.parent?.id === line.parent?.id)
        return prev
      known.set(line.id, line)
      return line
    })
  })
  const atBottom = () => !scroll || scroll.scrollTop + scroll.viewport.height >= scroll.scrollHeight - 1
  const latest = () => {
    if (scroll) scroll.stickyScroll = true
    scroll?.scrollTo(Infinity)
    setUnseen(0)
  }
  // Keyboard scrolling does not count as a manual scroll for the scrollbox, so stickiness is managed here.
  const scrollBy = (step: number) => {
    if (!scroll) return
    scroll.scrollBy(step)
    scroll.stickyScroll = atBottom()
    if (scroll.stickyScroll) setUnseen(0)
  }
  createEffect(
    on(
      () => lines().length,
      (count, prev) => {
        if (prev === undefined || count <= prev) return
        if (atBottom()) return setUnseen(0)
        setUnseen((value) => value + count - prev)
      },
    ),
  )

  const fail = (err: unknown) => context.ui.toast.show({ message: errorText(err), variant: "error" })

  const loadMembers = (channelID: string, key: string) =>
    void context.client.channel
      .members({ sessionID: props.sessionID, channelID })
      .then((ids) => {
        if (selected()?.key === key) setMembers([...ids])
      })
      .catch(() => setMembers([]))

  const loadPosts = () => {
    const item = selected()
    if (item?.kind !== "channel") return
    const channelID = item.summary.channel.id
    loadMembers(channelID, item.key)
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

  const discard = () => {
    const item = selected()
    setConfirming(false)
    if (item?.kind !== "channel") return
    const channel = item.summary.channel
    void context.client.channel
      .delete({ sessionID: props.sessionID, channelID: channel.id })
      .then(() => {
        known.clear()
        setPosts([])
        setMembers([])
        setSelectedKey("")
        return load()
      })
      .catch(fail)
  }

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
    context.data.on("channel.deleted", reload),
    context.data.on("channel.read", reload),
    context.data.on("mailbox.sent", reload),
    context.data.on("mailbox.read", reload),
  ]
  onCleanup(() => {
    if (timer) clearTimeout(timer)
    disposers.forEach((dispose) => dispose())
  })

  const selectedID = createMemo(() => selected()?.key)
  createEffect(
    on(
      selectedID,
      () => {
        known.clear()
        setPosts([])
        setMembers([])
        loadPosts()
        latest()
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
    mode: "global",
    priority: 20,
    enabled: () => focus() !== "input",
    commands: [
      {
        bind: "y,return",
        title: "Confirm delete",
        group: "Conversations",
        enabled: () => confirming(),
        run: discard,
      },
      {
        bind: "n,escape",
        title: "Cancel delete",
        group: "Conversations",
        enabled: () => confirming(),
        run: () => setConfirming(false),
      },
      {
        bind: "x",
        title: "Delete channel",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => setConfirming(true),
      },
      {
        bind: "up,k",
        title: "Previous",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => (focus() === "list" ? move(-1) : scrollBy(-1)),
      },
      {
        bind: "down,j",
        title: "Next",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => (focus() === "list" ? move(1) : scrollBy(1)),
      },
      {
        bind: "pageup",
        title: "Page up",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => scrollBy(-page()),
      },
      {
        bind: "pagedown",
        title: "Page down",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => scrollBy(page()),
      },
      { bind: "end", title: "Jump to latest", group: "Conversations", enabled: () => !confirming(), run: latest },
      {
        bind: "tab",
        title: "Switch pane",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => setFocus(focus() === "list" ? "transcript" : "list"),
      },
      {
        bind: "left,h",
        title: "Focus list",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => setFocus("list"),
      },
      {
        bind: "right,l",
        title: "Focus transcript",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => setFocus("transcript"),
      },
      {
        bind: "return",
        title: "Post to channel",
        group: "Conversations",
        enabled: () => !confirming(),
        run: compose,
      },
      {
        bind: "escape",
        title: "Back",
        group: "Conversations",
        enabled: () => !confirming(),
        run: () => (focus() === "transcript" ? setFocus("list") : props.onBack()),
      },
    ],
  }))
  context.keymap.layer(() => ({
    mode: "global",
    priority: 20,
    enabled: () => focus() === "input",
    commands: [{ bind: "escape", title: "Stop typing", group: "Conversations", run: leaveInput }],
  }))

  const hint = createMemo(() => {
    if (confirming()) return "y delete · n cancel"
    if (focus() === "input") return "enter send · esc stop typing"
    const post = selected()?.kind === "channel" ? " · enter post · x delete" : ""
    return focus() === "list"
      ? `↑/↓ select · tab transcript${post} · esc back`
      : `↑/↓ scroll · end latest · tab list${post} · esc list`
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
        <box width={listWidth()} flexShrink={0} gap={1}>
          <Section title="Channels" context={context} focused={focus() === "list"}>
            <Show when={channels().length > 0} fallback={<text fg={theme.text.muted}> none yet</text>}>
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
              fallback={<text fg={theme.text.muted}> none yet</text>}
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
              <box minWidth={0} flexShrink={0}>
                <box flexDirection="row" gap={2} minWidth={0}>
                  <text fg={theme.text.base} wrapMode="none" truncate flexGrow={1} minWidth={0}>
                    <b>{title(item())}</b>
                  </text>
                  <Show when={item().kind === "channel" && members().length > 0}>
                    <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                      {members().length} member{members().length === 1 ? "" : "s"}
                    </text>
                  </Show>
                  <Show when={item().kind === "direct"}>
                    <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                      read only
                    </text>
                  </Show>
                </box>
                <Show when={topic()}>
                  <text fg={theme.text.muted} wrapMode="none" truncate minWidth={0}>
                    {topic()}
                  </text>
                </Show>
                <Show when={confirming()}>
                  <text fg={theme.text.feedback.error.base} wrapMode="none" truncate minWidth={0}>
                    Delete {title(item())} and every post in it? y delete · n cancel
                  </text>
                </Show>
              </box>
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
            <Show when={selected()?.kind === "channel" && posts().length >= HISTORY}>
              <text fg={theme.text.muted}>Showing the latest {HISTORY} posts.</text>
            </Show>
            <Show when={lines().length > 0} fallback={<text fg={theme.text.muted}>Nothing said here yet.</text>}>
              <For each={lines()}>
                {(line) => (
                  <box paddingLeft={line.reply ? 2 : 0} minWidth={0}>
                    <Show when={line.parent}>
                      {(parent) => (
                        <text fg={theme.text.muted} wrapMode="none" truncate minWidth={0}>
                          ┆ {name(parent().from)}: {excerpt(parent().text, 120)}
                        </text>
                      )}
                    </Show>
                    <box flexDirection="row" minWidth={0}>
                      <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                        {line.reply ? "↳ " : ""}
                        {clock(line.time)} <span style={{ fg: color(name(line.from)) }}>{name(line.from)}</span>
                        {line.tag ? ` [${line.tag}]` : ""}:{" "}
                      </text>
                      <text fg={theme.text.base} wrapMode="word" flexGrow={1} minWidth={0}>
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
                  </box>
                )}
              </For>
            </Show>
          </scrollbox>
          <Show when={unseen() > 0}>
            <text fg={theme.text.base} wrapMode="none" truncate flexShrink={0}>
              ↓ {unseen()} new below · end jumps to latest
            </text>
          </Show>
          <Show when={selected()?.kind === "channel" && typing().length > 0}>
            <text fg={theme.text.muted} wrapMode="none" truncate flexShrink={0}>
              {typing().join(", ")} {typing().length === 1 ? "is" : "are"} typing…
            </text>
          </Show>
          <Show when={selected()?.kind === "channel" && focus() === "input"}>
            <box flexDirection="row" gap={1} minWidth={0} flexShrink={0}>
              <text fg={theme.text.formfield.selected} flexShrink={0}>
                you ›
              </text>
              <input
                ref={(value: InputRenderable) => {
                  input = value
                }}
                flexGrow={1}
                onSubmit={() => submit(input?.value ?? "")}
                placeholder="Post to the channel (@name wakes an agent)"
                placeholderColor={theme.text.muted}
                textColor={theme.text.formfield.base}
                focusedTextColor={theme.text.formfield.base}
                cursorColor={theme.text.formfield.base}
              />
            </box>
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
