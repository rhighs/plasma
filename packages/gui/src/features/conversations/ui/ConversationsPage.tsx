import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  createSupercodeTransport,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { browserOutboxStore, type OutboxStore } from "../model/conversationOutbox"
import {
  clock,
  display,
  excerpt,
  fromMessage,
  fromPost,
  HISTORY,
  pairKey,
  segments,
  thread,
  unseenAfter,
} from "../model/conversations"
import { useConversations } from "../model/useConversations"

type Props = {
  cwd: string
  transport?: Pick<SupercodeTransport, "connect" | "conversations">
  store?: OutboxStore
  links?: Readonly<Record<string, string>>
  onOpenSession?: (sessionId: string) => void
}

export function ConversationsPage({ cwd, transport, store, links = {}, onOpenSession }: Props) {
  const [client] = useState(() => transport ?? createSupercodeTransport())
  const [outbox] = useState(() => store ?? browserOutboxStore())
  const [roots, setRoots] = useState<{ id: string; title?: string }[]>([])
  const [rootID, setRootID] = useState("")
  const [state, setState] = useState<"loading" | "ready" | "unavailable">("loading")

  useEffect(() => {
    let active = true
    setState("loading")
    void (async () => {
      if ((await client.connect()) !== "connected") throw new Error("unavailable")
      const list = await client.conversations.rootSessions(cwd)
      if (!active) return
      setRoots(list)
      setRootID((cur) => (list.some((item) => item.id === cur) ? cur : (list[0]?.id ?? "")))
      setState("ready")
    })().catch(() => active && setState("unavailable"))
    return () => {
      active = false
    }
  }, [client, cwd])

  if (state === "loading") return <p className="text-[13px] text-content/55">Loading conversations…</p>
  if (state === "unavailable")
    return (
      <p className="text-[13px] text-content/55">
        Supercode server is unavailable. Conversations need a running server.
      </p>
    )
  if (!rootID) return <p className="text-[13px] text-content/55">No server sessions in this project yet.</p>

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <label className="flex items-center gap-2 text-[12px] text-content/65">
        Session tree
        <select
          aria-label="Session tree"
          value={rootID}
          onChange={(e) => setRootID(e.target.value)}
          className="min-w-0 max-w-xs truncate rounded-md border border-content/10 bg-transparent px-2 py-1 text-[12px] text-content"
        >
          {roots.map((item) => (
            <option key={item.id} value={item.id}>
              {item.title || item.id.slice(-8)}
            </option>
          ))}
        </select>
      </label>
      <Conversations
        key={rootID}
        sessionID={rootID}
        api={client.conversations}
        store={outbox}
        links={links}
        onOpenSession={onOpenSession}
      />
    </div>
  )
}

function Conversations({
  sessionID,
  api,
  store,
  links,
  onOpenSession,
}: {
  sessionID: string
  api: SupercodeTransport["conversations"]
  store: OutboxStore
  links: Readonly<Record<string, string>>
  onOpenSession?: (sessionId: string) => void
}) {
  const conv = useConversations({ sessionID, api, store })
  const [draft, setDraft] = useState("")
  const [replyTo, setReplyTo] = useState<string>()
  const [confirming, setConfirming] = useState(false)
  const [naming, setNaming] = useState("")
  const [unseen, setUnseen] = useState(0)
  const [failure, setFailure] = useState("")
  const scroll = useRef<HTMLDivElement>(null)
  const prevLen = useRef<number | undefined>(undefined)
  const stick = useRef(true)

  const sel = conv.selected
  const names = conv.mail.names
  const lines = useMemo(() => {
    if (!sel) return []
    if (sel.kind === "channel") return thread(conv.posts.map(fromPost))
    return thread(conv.mail.data.filter((msg) => pairKey(msg.from, msg.to) === sel.pair.key).map(fromMessage))
  }, [sel, conv.posts, conv.mail.data])
  const title =
    sel?.kind === "channel"
      ? `#${sel.summary.channel.name}`
      : sel
        ? `${display(sel.pair.a, names)} ↔ ${display(sel.pair.b, names)}`
        : ""

  useLayoutEffect(() => {
    stick.current = true
    prevLen.current = undefined
    setUnseen(0)
    setReplyTo(undefined)
    setConfirming(false)
  }, [sel?.key])

  useLayoutEffect(() => {
    const el = scroll.current
    if (!el) return
    const len = lines.length + conv.intents.length
    if (stick.current) {
      el.scrollTop = el.scrollHeight
      setUnseen(0)
    } else {
      const prev = prevLen.current
      setUnseen((n) => unseenAfter(prev, len, false, n))
    }
    prevLen.current = len
    if (stick.current && lines.length > 0 && conv.unread > 0) void conv.markRead()
  }, [lines.length, conv.intents.length, sel?.key, conv.unread])

  const onScroll = () => {
    const el = scroll.current
    if (!el) return
    stick.current = el.scrollTop + el.clientHeight >= el.scrollHeight - 4
    if (!stick.current) return
    setUnseen(0)
    if (conv.unread > 0) void conv.markRead()
  }
  const latest = () => {
    stick.current = true
    const el = scroll.current
    if (el) el.scrollTop = el.scrollHeight
    setUnseen(0)
    if (conv.unread > 0) void conv.markRead()
  }

  const submit = (e: FormEvent) => {
    e.preventDefault()
    const text = draft
    if (!text.trim()) return
    setDraft("")
    stick.current = true
    void conv.send(text, replyTo)
    setReplyTo(undefined)
  }
  const fail = (err: unknown) => setFailure(err instanceof Error ? err.message : String(err))

  const who = (id: string) => {
    const label = display(id, names)
    const gui = links[id]
    if (!gui || !onOpenSession) return <span className="font-medium text-content/85">{label}</span>
    return (
      <button type="button" onClick={() => onOpenSession(gui)} className="font-medium text-accent hover:underline">
        {label}
      </button>
    )
  }

  const channel = sel?.kind === "channel" ? sel.summary.channel : undefined

  return (
    <div className="flex min-h-[420px] min-w-0 flex-1 gap-4" data-conversations>
      <nav aria-label="Conversations" className="flex w-56 shrink-0 flex-col gap-3 overflow-y-auto">
        <ListSection label="Channels" empty="none yet" count={conv.items.filter((i) => i.kind === "channel").length}>
          {conv.items.map((item) =>
            item.kind !== "channel" ? null : (
              <Row
                key={item.key}
                active={item.key === sel?.key}
                label={`#${item.summary.channel.name}`}
                badge={
                  item.summary.unread > 0
                    ? `${item.summary.unread}${item.summary.mentions > 0 ? ` @${item.summary.mentions}` : ""}`
                    : ""
                }
                onSelect={() => conv.select(item.key)}
              />
            ),
          )}
        </ListSection>
        <ListSection
          label="Agent mailbox"
          empty="none yet"
          count={conv.items.filter((i) => i.kind === "direct").length}
        >
          {conv.items.map((item) =>
            item.kind !== "direct" ? null : (
              <Row
                key={item.key}
                active={item.key === sel?.key}
                label={`${display(item.pair.a, names)} ↔ ${display(item.pair.b, names)}`}
                badge={String(item.pair.count)}
                onSelect={() => conv.select(item.key)}
              />
            ),
          )}
        </ListSection>
        <form
          className="flex flex-col gap-1.5"
          onSubmit={(e) => {
            e.preventDefault()
            const name = naming.trim()
            if (!name) return
            setNaming("")
            conv.create(name).catch(fail)
          }}
        >
          <input
            aria-label="New channel name"
            value={naming}
            onChange={(e) => setNaming(e.target.value)}
            placeholder="New channel"
            className="rounded-md border border-content/10 bg-transparent px-2 py-1 text-[12px] text-content placeholder:text-content/35"
          />
          <SecondaryButton type="submit" disabled={!naming.trim()}>
            Create channel
          </SecondaryButton>
        </form>
      </nav>

      <section aria-label={title || "Conversation"} className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
        {conv.status === "error" ? (
          <p role="alert" className="text-[12px] text-red-400">
            Could not load conversations: {conv.error}
          </p>
        ) : null}
        {conv.status !== "error" && conv.error ? (
          <p role="alert" className="text-[12px] text-red-400">
            {conv.error}
          </p>
        ) : null}
        {failure ? (
          <p role="alert" className="text-[12px] text-red-400">
            {failure}
          </p>
        ) : null}
        {!sel ? (
          <p className="text-[13px] text-content/55">No conversations in this session tree yet.</p>
        ) : (
          <>
            <header className="flex min-w-0 items-center gap-2">
              <h3 className="min-w-0 flex-1 truncate text-[14px] font-medium text-content">{title}</h3>
              <span className="shrink-0 text-[12px] text-content/55" data-mode={channel ? "write" : "read-only"}>
                {channel
                  ? `${conv.members.length} member${conv.members.length === 1 ? "" : "s"}`
                  : "Read only: agent messages are observed, not sent from here"}
              </span>
              {conv.unread > 0 ? (
                <>
                  <span className="shrink-0 text-[12px] text-content/70">{conv.unread} unread</span>
                  <SecondaryButton onClick={() => void conv.markRead()}>Mark read</SecondaryButton>
                </>
              ) : null}
              {!conv.live ? <span className="shrink-0 text-[12px] text-content/55">Reconnecting…</span> : null}
              {channel ? (
                confirming ? (
                  <>
                    <SecondaryButton
                      danger
                      onClick={() => {
                        setConfirming(false)
                        conv.remove().catch(fail)
                      }}
                    >
                      Delete {title} and its posts
                    </SecondaryButton>
                    <SecondaryButton onClick={() => setConfirming(false)}>Cancel</SecondaryButton>
                  </>
                ) : (
                  <SecondaryButton danger onClick={() => setConfirming(true)}>
                    Delete channel
                  </SecondaryButton>
                )
              ) : null}
            </header>
            {channel?.topic ? <p className="truncate text-[12px] text-content/55">{channel.topic}</p> : null}
            {channel && conv.members.length > 0 ? (
              <p className="truncate text-[12px] text-content/45">
                {conv.members.map((id) => display(id, names)).join(", ")}
              </p>
            ) : null}

            <div
              ref={scroll}
              onScroll={onScroll}
              role="log"
              aria-label="Messages"
              className="min-h-0 flex-1 overflow-y-auto rounded-md border border-content/10 p-3"
            >
              {channel && conv.posts.length >= HISTORY ? (
                <p className="mb-2 text-[12px] text-content/45">Showing the latest {HISTORY} posts.</p>
              ) : null}
              {lines.length === 0 && conv.intents.length === 0 ? (
                <p className="text-[13px] text-content/55">Nothing said here yet.</p>
              ) : null}
              <ul className="flex flex-col gap-2">
                {lines.map((line) => (
                  <li key={line.id} className={line.reply ? "ml-5" : ""} data-post={line.id}>
                    {line.parent ? (
                      <p className="truncate text-[11px] text-content/45">
                        ┆ {display(line.parent.from, names)}: {excerpt(line.parent.text, 120)}
                      </p>
                    ) : null}
                    <div className="text-[13px] text-content">
                      <span className="mr-1.5 text-[11px] text-content/45">
                        {line.reply ? "↳ " : ""}
                        {clock(line.time)}
                      </span>
                      {who(line.from)}
                      {line.tag ? <span className="ml-1 text-[11px] text-content/45">[{line.tag}]</span> : null}
                      <span className="text-content/45">: </span>
                      <span className="whitespace-pre-wrap break-words">
                        {segments(line.text, names).map((part, i) =>
                          part.mention ? (
                            <strong key={i} className="font-semibold text-accent">
                              {part.text}
                            </strong>
                          ) : (
                            part.text
                          ),
                        )}
                      </span>
                      {channel ? (
                        <button
                          type="button"
                          onClick={() => setReplyTo(line.id)}
                          className="ml-2 text-[11px] text-content/45 hover:text-content"
                        >
                          Reply
                        </button>
                      ) : null}
                    </div>
                  </li>
                ))}
                {conv.intents.map((intent) => (
                  <li key={intent.id} data-intent={intent.state} className="text-[13px] text-content/70">
                    <span className="mr-1.5 text-[11px] text-content/45">you</span>
                    <span className="whitespace-pre-wrap break-words">{intent.text}</span>
                    <span className="ml-2 text-[11px]">
                      {intent.state === "sending" ? "Sending…" : null}
                      {intent.state === "unknown" ? "Not confirmed. It may or may not have been delivered." : null}
                      {intent.state === "refused" ? `Not sent: ${intent.error}` : null}
                    </span>
                    {intent.state === "unknown" ? (
                      <button
                        type="button"
                        onClick={() => void conv.retry(intent.id)}
                        className="ml-2 text-[11px] text-accent hover:underline"
                      >
                        Retry
                      </button>
                    ) : null}
                    {intent.state !== "sending" ? (
                      <button
                        type="button"
                        onClick={() => conv.dismiss(intent.id)}
                        className="ml-2 text-[11px] text-content/45 hover:text-content"
                      >
                        Dismiss
                      </button>
                    ) : null}
                  </li>
                ))}
              </ul>
            </div>
            {unseen > 0 ? (
              <button
                type="button"
                onClick={latest}
                className="self-center rounded-md bg-content/10 px-2.5 py-1 text-[12px] text-content"
              >
                ↓ {unseen} new below · Jump to latest
              </button>
            ) : null}
            {channel ? (
              <form onSubmit={submit} className="flex flex-col gap-1.5">
                {replyTo ? (
                  <p className="flex items-center gap-2 text-[11px] text-content/55">
                    Replying to {excerpt(conv.posts.find((p) => p.id === replyTo)?.text ?? "", 60)}
                    <button
                      type="button"
                      onClick={() => setReplyTo(undefined)}
                      className="text-content/45 hover:text-content"
                    >
                      Cancel
                    </button>
                  </p>
                ) : null}
                <div className="flex gap-2">
                  <input
                    aria-label="Post to the channel"
                    value={draft}
                    onChange={(e) => setDraft(e.target.value)}
                    placeholder="Post to the channel (@name wakes an agent)"
                    className="min-w-0 flex-1 rounded-md border border-content/10 bg-transparent px-2 py-1.5 text-[13px] text-content placeholder:text-content/35"
                  />
                  <SecondaryButton type="submit" disabled={!draft.trim()}>
                    Send
                  </SecondaryButton>
                </div>
              </form>
            ) : null}
          </>
        )}
      </section>
    </div>
  )
}

function ListSection({
  label,
  empty,
  count,
  children,
}: {
  label: string
  empty: string
  count: number
  children: ReactNode
}) {
  return (
    <div className="flex flex-col gap-0.5">
      <h4 className="text-[11px] font-medium uppercase tracking-wide text-content/45">{label}</h4>
      {count === 0 ? <p className="text-[12px] text-content/45">{empty}</p> : children}
    </div>
  )
}

function Row({
  active,
  label,
  badge,
  onSelect,
}: {
  active: boolean
  label: string
  badge: string
  onSelect: () => void
}) {
  return (
    <button
      type="button"
      aria-current={active ? "true" : undefined}
      onClick={onSelect}
      className={`flex min-w-0 items-center gap-2 rounded-md px-2 py-1 text-left text-[12px] ${
        active ? "bg-content/10 text-content" : "text-content/65 hover:bg-content/5"
      }`}
    >
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {badge ? <span className="shrink-0 text-[11px] text-content/70">{badge}</span> : null}
    </button>
  )
}
