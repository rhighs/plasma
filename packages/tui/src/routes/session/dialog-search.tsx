import { createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from "solid-js"
import { useTerminalDimensions } from "@opentui/solid"
import { useClient } from "../../context/client"
import { useData } from "../../context/data"
import { useTheme } from "../../context/theme"
import { DialogSelect, type DialogSelectOption, type DialogSelectRef } from "../../ui/dialog-select"
import { useDialog } from "../../ui/dialog"
import { useToast } from "../../ui/toast"
import { sheetGutter } from "../../ui/layout"
import { Locale } from "../../util/locale"
import { searchKey, searchSnippet, type SearchHit, type SearchIndex } from "./search"

// Typing settles before a query scans the index; the dialog lists at most this many matches.
const QUERY_DELAY = 80
const RESULT_LIMIT = 200

export function DialogSearch(props: {
  sessionID: string
  index: SearchIndex
  query: string
  selected?: string
  onQuery: (query: string, hits: SearchHit[]) => void
  onMove: (hit: SearchHit) => void
  onSelect: (hit: SearchHit) => void
}) {
  const data = useData()
  const client = useClient()
  const dialog = useDialog()
  const toast = useToast()
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()
  const gutter = createMemo(() => sheetGutter(dimensions().width))
  const [query, setQuery] = createSignal("")
  const [hits, setHits] = createSignal<SearchHit[]>([])
  const [indexing, setIndexing] = createSignal(false)
  const [grown, setGrown] = createSignal(0)
  let select: DialogSelectRef<string> | undefined
  let pending = false
  let selected = props.selected
  let moved: string | undefined
  let timer: ReturnType<typeof setTimeout> | undefined

  onMount(() => {
    dialog.setSize("large")
    if (props.index.history.complete || !data.session.message.more(props.sessionID)) return
    // History older than the store's window is indexed from the server a page at a time while the dialog is open.
    const controller = new AbortController()
    onCleanup(() => controller.abort())
    setIndexing(true)
    void (async () => {
      while (!props.index.history.complete) {
        const cursor = props.index.history.cursor
        const page = await client.api.message.list(
          { sessionID: props.sessionID, limit: 200, ...(cursor ? { cursor } : { order: "desc" }) },
          { signal: controller.signal },
        )
        props.index.add(page.data)
        props.index.history.cursor = page.cursor.next ?? undefined
        props.index.history.complete = !page.cursor.next
        setGrown((value) => value + 1)
      }
    })()
      .catch((error) => {
        if (!controller.signal.aborted) toast.error(error)
      })
      .finally(() => setIndexing(false))
  })

  const run = () => {
    timer = undefined
    props.index.add(untrack(() => data.session.message.list(props.sessionID)))
    const next = props.index.search(query())
    pending = false
    setHits(next)
    props.onQuery(query(), next)
    const keys = next.slice(0, RESULT_LIMIT).map((hit) => searchKey(hit.entry))
    const target = keys.find((key) => key === selected) ?? keys[0]
    if (target && target !== moved) select?.moveTo(target)
  }
  createEffect(
    on([query, grown], () => {
      if (timer) clearTimeout(timer)
      timer = setTimeout(run, QUERY_DELAY)
    }),
  )
  onCleanup(() => {
    if (timer) clearTimeout(timer)
  })

  const options = createMemo((): DialogSelectOption<string>[] => {
    const length = query().trim().length
    return hits()
      .slice(0, RESULT_LIMIT)
      .map((hit) => {
        const snippet = searchSnippet(hit, length)
        return {
          title: snippet.before + snippet.match + snippet.after,
          titleView: (
            <>
              {snippet.before}
              <span style={{ bold: true, underline: true }}>{snippet.match}</span>
              {snippet.after}
            </>
          ),
          value: searchKey(hit.entry),
          footer: `${hit.entry.label} · ${Locale.time(hit.entry.created)}`,
          onSelect: () => props.onSelect(hit),
        }
      })
  })
  const find = (key: string) => hits().find((hit) => searchKey(hit.entry) === key)

  return (
    <DialogSelect
      title="Search session"
      placeholder="Search prompts, replies, reasoning and tool output"
      skipFilter
      preserveSelection
      options={options()}
      ref={(ref) => {
        select = ref
        if (props.query) ref.setFilter(props.query)
      }}
      onFilter={(value) => {
        pending = true
        setQuery(value)
      }}
      onMove={(option) => {
        // The list resets its selection on every keystroke; ignore that until the settled query has results.
        if (pending) return
        selected = option.value
        moved = option.value
        const hit = find(option.value)
        if (hit) props.onMove(hit)
      }}
      emptyView={
        <box paddingLeft={gutter()} paddingRight={gutter()}>
          <text fg={theme.text.muted}>Type to search this session</text>
        </box>
      }
      noMatchView={
        <box paddingLeft={gutter()} paddingRight={gutter()}>
          <text fg={theme.text.muted}>{indexing() ? "Searching older messages…" : "No matches"}</text>
        </box>
      }
      footer={
        <text fg={theme.text.muted}>
          {[
            query().trim() ? `${hits().length} ${hits().length === 1 ? "match" : "matches"}` : undefined,
            hits().length > RESULT_LIMIT ? `showing the newest ${RESULT_LIMIT}` : undefined,
            indexing() ? "indexing older messages…" : undefined,
          ]
            .filter(Boolean)
            .join(" · ")}
        </text>
      }
    />
  )
}
