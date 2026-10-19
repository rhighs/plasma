import type { ChannelPost, ChannelSummary } from "@supercode/client"
import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import type {
  SupercodeConversationsApi,
  SupercodeMailboxTree,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  deliver,
  discard,
  enqueue,
  loadIntents,
  reconcile,
  resend,
  saveIntents,
  settle,
  type Intent,
  type OutboxStore,
} from "./conversationOutbox"
import { HISTORY, mergePosts, pairs } from "./conversations"

const RELOAD_MS = 100
const RECONNECT_MS = 1000

export type ConversationsApi = Pick<
  SupercodeConversationsApi,
  "channels" | "mailboxTree" | "posts" | "markRead" | "members" | "post" | "createChannel" | "deleteChannel" | "watch"
>

const errText = (err: unknown) => (err instanceof Error ? err.message : String(err))

const delay = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, ms)
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer)
        resolve()
      },
      { once: true },
    )
  })

export function useConversations(opts: { sessionID: string; api: ConversationsApi; store: OutboxStore }) {
  const { sessionID, api, store } = opts
  const [channels, setChannels] = useState<ChannelSummary[]>([])
  const [mail, setMail] = useState<SupercodeMailboxTree>({ data: [], names: {} })
  const [posts, setPosts] = useState<ChannelPost[]>([])
  const [members, setMembers] = useState<string[]>([])
  const [selectedKey, setSelectedKey] = useState("")
  const [intents, setIntents] = useState<Intent[]>(() => loadIntents(store))
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading")
  const [live, setLive] = useState(false)
  const [error, setError] = useState("")
  const keyRef = useRef(selectedKey)
  keyRef.current = selectedKey
  const channelsRef = useRef(channels)
  channelsRef.current = channels
  const intentsRef = useRef(intents)
  const inflight = useRef(new Set<string>())

  const commit = useCallback(
    (next: Intent[]) => {
      intentsRef.current = next
      setIntents(next)
      saveIntents(store, next)
    },
    [store],
  )

  const items = useMemo(
    () => [
      ...channels.map((summary) => ({ kind: "channel" as const, key: `channel:${summary.channel.id}`, summary })),
      ...pairs(mail.data).map((pair) => ({ kind: "direct" as const, key: `direct:${pair.key}`, pair })),
    ],
    [channels, mail],
  )
  const selected = items.find((item) => item.key === selectedKey) ?? items[0]
  const channelID = selected?.kind === "channel" ? selected.summary.channel.id : undefined
  const unread = selected?.kind === "channel" ? selected.summary.unread : 0

  const loadPosts = useCallback(
    async (id: string) => {
      const list = await api.posts({ sessionID, channelID: id, last: HISTORY })
      if (keyRef.current !== `channel:${id}`) return
      setPosts((prev) => mergePosts(prev, list))
      setMembers(await api.members({ sessionID, channelID: id }).catch(() => []))
    },
    [api, sessionID],
  )

  const load = useCallback(async () => {
    const [list, tree] = await Promise.all([api.channels(sessionID), api.mailboxTree(sessionID)]).catch((err) => {
      setError(errText(err))
      setStatus("error")
      return []
    })
    if (!list || !tree) return
    setChannels(list)
    setMail(tree)
    setError("")
    setStatus("ready")
  }, [api, sessionID])

  const selectedRef = useRef(selected)
  selectedRef.current = selected
  const reload = useCallback(async () => {
    await load()
    const cur = selectedRef.current
    if (cur?.kind === "channel") await loadPosts(cur.summary.channel.id).catch(() => undefined)
  }, [load, loadPosts])

  useEffect(() => {
    setStatus("loading")
    setChannels([])
    setMail({ data: [], names: {} })
    setSelectedKey("")
    void load()
  }, [load])

  useEffect(() => {
    if (selected && selected.key !== selectedKey) setSelectedKey(selected.key)
  }, [selected, selectedKey])

  useEffect(() => {
    setPosts([])
    setMembers([])
    if (!channelID) return
    void loadPosts(channelID).catch((err) => setError(errText(err)))
  }, [channelID, loadPosts])

  const markRead = useCallback(async () => {
    if (!channelID) return
    await api
      .markRead({ sessionID, channelID })
      .then(load)
      .catch((err) => setError(errText(err)))
  }, [api, channelID, load, sessionID])

  useEffect(() => {
    const ctl = new AbortController()
    let timer: ReturnType<typeof setTimeout> | undefined
    const schedule = () => {
      clearTimeout(timer)
      timer = setTimeout(() => void reload(), RELOAD_MS)
    }
    void (async () => {
      while (!ctl.signal.aborted) {
        await api
          .watch(ctl.signal, (type) => {
            if (type === "server.connected") {
              setLive(true)
              schedule()
              return
            }
            if (type.startsWith("channel.") || type.startsWith("mailbox.")) schedule()
          })
          .catch(() => undefined)
        setLive(false)
        if (ctl.signal.aborted) return
        await delay(RECONNECT_MS, ctl.signal)
        schedule()
      }
    })()
    return () => {
      ctl.abort()
      clearTimeout(timer)
    }
  }, [api, reload])

  const run = useCallback(
    async (intent: Intent) => {
      if (inflight.current.has(intent.id)) return
      inflight.current.add(intent.id)
      const outcome = await deliver(api, intent)
      inflight.current.delete(intent.id)
      commit(settle(intentsRef.current, intent.id, outcome))
      if (outcome.kind === "known") {
        setPosts((prev) => (keyRef.current === `channel:${intent.channelID}` ? mergePosts(prev, [outcome.post]) : prev))
        await load()
      }
    },
    [api, commit, load],
  )

  const send = useCallback(
    async (text: string, replyTo?: string) => {
      if (!channelID || !text.trim()) return
      const next = enqueue(intentsRef.current, { sessionID, channelID, text, ...(replyTo ? { replyTo } : {}) })
      commit(next.intents)
      await run(next.intent)
    },
    [channelID, commit, run, sessionID],
  )

  const retry = useCallback(
    async (id: string) => {
      const next = resend(intentsRef.current, id)
      commit(next)
      const intent = next.find((item) => item.id === id)
      if (intent?.state === "sending") await run(intent)
    },
    [commit, run],
  )

  const dismiss = useCallback((id: string) => commit(discard(intentsRef.current, id)), [commit])

  useEffect(() => {
    const stale = intentsRef.current.filter((item) => item.sessionID === sessionID && item.state === "unknown")
    void Promise.all(
      stale.map(async (intent) => {
        const outcome = await reconcile(api, intent)
        if (outcome.kind === "known") commit(settle(intentsRef.current, intent.id, outcome))
      }),
    )
  }, [api, commit, sessionID])

  const create = useCallback(
    async (name: string, topic?: string) => {
      const info = await api.createChannel({ sessionID, name, ...(topic ? { topic } : {}) })
      await load()
      setSelectedKey(`channel:${info.id}`)
    },
    [api, load, sessionID],
  )

  const remove = useCallback(async () => {
    if (!channelID) return
    await api.deleteChannel({ sessionID, channelID })
    commit(intentsRef.current.filter((item) => item.channelID !== channelID))
    setSelectedKey("")
    setPosts([])
    await load()
  }, [api, channelID, commit, load, sessionID])

  const select = useCallback((key: string) => setSelectedKey(key), [])

  return {
    status,
    error,
    live,
    items,
    selected,
    posts,
    members,
    mail,
    intents: intents.filter((item) => item.sessionID === sessionID && item.channelID === channelID),
    send,
    retry,
    dismiss,
    create,
    remove,
    select,
    reload,
    unread,
    markRead,
  }
}
