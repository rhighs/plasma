import { DateTime } from "effect"
import { useRef, useState } from "react"
import {
  Pressable,
  ScrollView,
  Text,
  View,
  type LayoutChangeEvent,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
} from "react-native"
import { useTheme, type Theme } from "../theme/index.js"

/**
 * The live transcript. A turn is a prompt, its work folded behind one line, and the answer.
 * Messages are applied by identity, and a gap in the stream is its own row.
 */

/** Why the stream is not continuous at one point. `missing` is a gap the client detected itself. */
type TranscriptGapReason = "anchor_unavailable" | "queue_overflow" | "machine_restarted" | "missing"

interface TranscriptMessageEntry {
  readonly kind: "message"
  readonly id: string
  /** The wire message verbatim: the relay hands the machine's JSON over undecoded. */
  readonly payload: unknown
}

interface TranscriptGapEntry {
  readonly kind: "gap"
  readonly id: string
  readonly reason: TranscriptGapReason
}

type TranscriptEntry = TranscriptMessageEntry | TranscriptGapEntry

/** What the reader holds: delivered messages in stream order, with announced gaps in place. */
export interface TranscriptState {
  readonly entries: ReadonlyArray<TranscriptEntry>
  /** The highest live sequence applied. A frame at or behind it is a duplicate. */
  readonly seq?: number
}

/** One replay window: the control plane's answer to a subscription's anchor. */
interface ReplayWindow {
  readonly messages: ReadonlyArray<unknown>
  readonly anchor?: string
}

export function emptyTranscript(): TranscriptState {
  return { entries: [] }
}

/** The message id, or nothing when the value is not a message. The relayed page is opaque JSON. */
function idOf(payload: unknown): string | undefined {
  const id = messageOf(payload)?.["id"]
  return typeof id === "string" && id !== "" ? id : undefined
}

/** The message inside whatever carried it: a live event may name it under `message`. */
function messageOf(payload: unknown): Record<string, unknown> | undefined {
  const record = asRecord(payload)
  if (record === undefined) return undefined
  if (typeof record["id"] === "string") return record
  const wrapped = asRecord(record["message"])
  return wrapped !== undefined && typeof wrapped["id"] === "string" ? wrapped : record
}

/** A window is detected by its `messages` field, not by its event name. */
export function windowOf(event: unknown): ReplayWindow | undefined {
  const record = asRecord(event)
  if (record === undefined || !Array.isArray(record["messages"])) return undefined
  const anchor = record["anchor"]
  return { messages: record["messages"], ...(typeof anchor === "string" ? { anchor } : {}) }
}

/** Merges a replay window. A held message is replaced in place, so a duplicate window renders nothing twice. */
export function applyWindow(state: TranscriptState, replay: ReplayWindow): TranscriptState {
  const entries = state.entries.slice()
  const held = indexOf(entries)
  for (const payload of replay.messages) {
    const id = idOf(payload)
    if (id === undefined) continue
    const at = held.get(id)
    if (at === undefined) {
      held.set(id, entries.length)
      entries.push({ kind: "message", id, payload })
      continue
    }
    entries[at] = { kind: "message", id, payload }
  }
  return { ...state, entries }
}

/**
 * Applies one live message. A frame at or behind the high-water mark is a duplicate and is dropped.
 * A skipped sequence is not a hole: a window in between may have filled it. Holes come only from `noteGap`.
 */
export function applyMessage(state: TranscriptState, payload: unknown, seq?: number): TranscriptState {
  const id = idOf(payload)
  if (id === undefined) return state
  if (seq !== undefined && state.seq !== undefined && seq <= state.seq) return state
  const entries = state.entries.slice()
  const at = indexOf(entries).get(id)
  if (at === undefined) entries.push({ kind: "message", id, payload })
  else entries[at] = { kind: "message", id, payload }
  return { entries, seq: seq === undefined ? state.seq : Math.max(state.seq ?? seq, seq) }
}

/** Records a hole from a `resync_required` frame. A repeated notice for the same hole is not stacked. */
export function noteGap(state: TranscriptState, reason: TranscriptGapReason): TranscriptState {
  const last = state.entries[state.entries.length - 1]
  if (last !== undefined && last.kind === "gap") return state
  return { ...state, entries: [...state.entries, { kind: "gap", id: `gap_${state.entries.length}`, reason }] }
}

/** The newest message the reader holds: the anchor a reconnect resumes from. */
export function anchorOf(state: TranscriptState): string | undefined {
  for (let index = state.entries.length - 1; index >= 0; index -= 1) {
    const entry = state.entries[index]
    if (entry !== undefined && entry.kind === "message") return entry.id
  }
  return undefined
}

function indexOf(entries: ReadonlyArray<TranscriptEntry>): Map<string, number> {
  const held = new Map<string, number>()
  entries.forEach((entry, at) => {
    if (entry.kind === "message") held.set(entry.id, at)
  })
  return held
}

export type ToolState = "streaming" | "running" | "completed" | "error"

/** One file a tool changed, with the counts the summary strip shows. */
export interface TranscriptChange {
  readonly file: string
  readonly additions: number
  readonly deletions: number
  readonly status: "added" | "deleted" | "modified"
}

interface PromptRow {
  readonly kind: "prompt"
  readonly id: string
  readonly at?: number
  readonly text: string
}

interface ReplyRow {
  readonly kind: "reply"
  readonly id: string
  readonly at?: number
  readonly text: string
  /** The provider response has not finished, so the text is still arriving. */
  readonly streaming: boolean
}

interface ThinkingRow {
  readonly kind: "thinking"
  readonly id: string
  readonly at?: number
  readonly text: string
}

export interface ToolRow {
  readonly kind: "tool"
  readonly id: string
  readonly at?: number
  readonly name: string
  readonly verb: string
  readonly target?: string
  readonly state: ToolState
  /** Raw output kept behind the row's expander, already capped for a phone. */
  readonly detail?: string
  readonly detailTruncated?: boolean
  readonly changes: ReadonlyArray<TranscriptChange>
  readonly duration?: number
  /** The tool runs in the background, so the turn may continue without it. */
  readonly background?: boolean
}

interface NoteRow {
  readonly kind: "note"
  readonly id: string
  readonly at?: number
  readonly text: string
  readonly tone: "info" | "warning" | "danger"
}

interface GapRow {
  readonly kind: "gap"
  readonly id: string
  readonly reason: TranscriptGapReason
}

export type TranscriptRow = PromptRow | ReplyRow | ThinkingRow | ToolRow | NoteRow | GapRow

/** The transcript's rows in stream order, with gap markers. */
export function rowsOf(state: TranscriptState): ReadonlyArray<TranscriptRow> {
  return state.entries.flatMap((entry) =>
    entry.kind === "gap" ? [gapRow(entry)] : rowsOfMessage(entry.id, entry.payload),
  )
}

function gapRow(entry: TranscriptGapEntry): GapRow {
  return { kind: "gap", id: entry.id, reason: entry.reason }
}

function rowsOfMessage(id: string, payload: unknown): ReadonlyArray<TranscriptRow> {
  const message = messageOf(payload)
  if (message === undefined) return []
  // A row's instant is when it settled: the completion when there is one, and
  // the creation time while it is still arriving.
  const time = asRecord(message["time"])
  const at = millisOf(time?.["completed"]) ?? millisOf(time?.["streamed"]) ?? millisOf(time?.["created"])
  switch (message["type"]) {
    case "user": {
      const text = stringOf(message["text"])
      return text === undefined || text === "" ? [] : [{ kind: "prompt", id, at, text }]
    }
    case "assistant":
      return rowsOfAssistant(id, message, at)
    case "system":
    case "synthetic": {
      // Both are written by the app rather than by a person; a description is
      // the human-facing summary when one was set.
      const text = stringOf(message["description"]) ?? stringOf(message["text"])
      return text === undefined || text === "" ? [] : [{ kind: "note", id, at, text, tone: "info" }]
    }
    case "skill": {
      const name = stringOf(message["name"]) ?? stringOf(message["skill"])
      return name === undefined ? [] : [{ kind: "note", id, at, text: `Loaded the ${name} skill`, tone: "info" }]
    }
    case "shell":
      return [shellRow(id, message, at)]
    case "compaction":
      return [compactionRow(id, message, at)]
    default:
      // `idle` closes a turn; switch messages are bookkeeping the reader does not need.
      return []
  }
}

function rowsOfAssistant(
  id: string,
  message: Record<string, unknown>,
  at: number | undefined,
): ReadonlyArray<TranscriptRow> {
  const content = Array.isArray(message["content"]) ? message["content"] : []
  const settled = isSettled(message)
  const rows = content.flatMap((item, index): ReadonlyArray<TranscriptRow> => {
    const part = asRecord(item)
    if (part === undefined) return []
    const partID = `${id}#${index}`
    if (part["type"] === "text") {
      const text = stringOf(part["text"])
      return text === undefined || text === "" ? [] : [{ kind: "reply", id: partID, at, text, streaming: !settled }]
    }
    if (part["type"] === "reasoning") {
      const text = stringOf(part["text"])
      return text === undefined || text === "" ? [] : [{ kind: "thinking", id: partID, at, text }]
    }
    if (part["type"] === "tool") return [toolRow(partID, part, at)]
    return []
  })
  const failure = stringOf(asRecord(message["error"])?.["message"])
  if (failure === undefined || failure === "") return rows
  const note: NoteRow = { kind: "note", id: `${id}#error`, at, text: failure, tone: "danger" }
  return [...rows, note]
}

/**
 * Whether the provider response has finished.
 *
 * A message that failed before it streamed is settled too, and reading it as
 * still-streaming would leave a caret on a turn that is over.
 */
function isSettled(message: Record<string, unknown>): boolean {
  if (message["error"] !== undefined || message["finish"] !== undefined) return true
  const time = asRecord(message["time"])
  return time !== undefined && (time["streamed"] !== undefined || time["completed"] !== undefined)
}

function toolRow(id: string, tool: Record<string, unknown>, at: number | undefined): ToolRow {
  const name = stringOf(tool["name"]) ?? "tool"
  const state = asRecord(tool["state"]) ?? {}
  const input = asRecord(state["input"]) ?? {}
  const status = stringOf(state["status"])
  const target = targetOf(name, input)
  return {
    kind: "tool",
    id,
    at,
    name,
    verb: verbOf(name),
    ...(target === undefined ? {} : { target }),
    state: toolStateOf(status),
    ...detailOf(state),
    changes: changesOf(asRecord(state["metadata"])?.["files"]),
    ...durationOf(tool["time"]),
    ...(input["background"] === true ? { background: true } : {}),
  }
}

function shellRow(id: string, message: Record<string, unknown>, at: number | undefined): ToolRow {
  const command = stringOf(message["command"]) ?? "a command"
  const exit = typeof message["exit"] === "number" ? message["exit"] : undefined
  const status = stringOf(message["status"])
  const output = asRecord(message["output"])
  const text = stringOf(output?.["output"])
  const truncated = output?.["truncated"] === true
  // A shell that was killed or timed out did not succeed, whether or not it
  // reported an exit code, and a row that says "completed" there would be a
  // lie the reader cannot see through.
  const failed = status === "timeout" || status === "killed" || (exit !== undefined && exit !== 0)
  return {
    kind: "tool",
    id,
    at,
    name: "shell",
    verb: verbOf("shell"),
    target: command,
    state: status === "running" ? "running" : failed ? "error" : "completed",
    ...(text === undefined || text === "" ? {} : detailOfText(text, truncated)),
    changes: [],
    ...durationOf(message["time"]),
  }
}

function compactionRow(id: string, message: Record<string, unknown>, at: number | undefined): NoteRow {
  const reason = message["reason"] === "manual" ? "by hand" : "automatically"
  if (message["status"] === "failed") {
    const failure = stringOf(asRecord(message["error"])?.["message"]) ?? "the provider refused"
    return { kind: "note", id, at, text: `Compacting the context failed ${reason}: ${failure}`, tone: "danger" }
  }
  if (message["status"] === "running") {
    return { kind: "note", id, at, text: `Compacting the context ${reason}…`, tone: "info" }
  }
  return { kind: "note", id, at, text: `Compacted the context ${reason}`, tone: "info" }
}

function toolStateOf(status: string | undefined): ToolState {
  if (status === "completed") return "completed"
  if (status === "running") return "running"
  if (status === "error") return "error"
  return "streaming"
}

/** The verb for a tool row, one per tool name. */
function verbOf(name: string): string {
  if (name === "read") return "Read"
  if (name === "edit") return "Edited"
  if (name === "write") return "Wrote"
  if (name === "patch") return "Patched"
  if (name === "glob" || name === "grep") return "Searched"
  if (name === "shell") return "Ran"
  if (name === "webfetch") return "Fetched"
  if (name === "websearch") return "Searched the web"
  if (name === "subagent") return "Ran a subagent"
  if (name === "workflow") return "Ran a workflow"
  if (name === "question") return "Asked"
  if (name === "skill") return "Loaded a skill"
  return `Called ${name}`
}

/** The one input field worth showing beside the verb, per tool. */
function targetOf(name: string, input: Record<string, unknown>): string | undefined {
  if (name === "shell") return stringOf(input["command"])
  if (name === "subagent" || name === "workflow") return stringOf(input["description"]) ?? stringOf(input["agent"])
  if (name === "question") return stringOf(input["question"]) ?? firstString(input["questions"])
  if (name === "grep") return stringOf(input["pattern"])
  if (name === "webfetch" || name === "websearch") return stringOf(input["url"]) ?? stringOf(input["query"])
  return (
    stringOf(input["path"]) ??
    stringOf(input["filePath"]) ??
    stringOf(input["pattern"]) ??
    stringOf(input["query"]) ??
    stringOf(input["description"]) ??
    stringOf(input["skill"]) ??
    stringOf(input["name"])
  )
}

/** Detail shown behind a row's expander. */
const detailLimit = 4_000

function detailOf(state: Record<string, unknown>): { readonly detail?: string; readonly detailTruncated?: boolean } {
  if (state["status"] === "error") {
    const failure = stringOf(asRecord(state["error"])?.["message"])
    return failure === undefined || failure === "" ? {} : { detail: failure }
  }
  const content = Array.isArray(state["content"]) ? state["content"] : []
  for (const item of content) {
    const part = asRecord(item)
    if (part?.["type"] !== "text") continue
    const text = stringOf(part["text"])
    if (text !== undefined && text !== "") return detailOfText(text, false)
  }
  return {}
}

function detailOfText(
  text: string,
  truncated: boolean,
): { readonly detail: string; readonly detailTruncated: boolean } {
  const capped = text.length > detailLimit
  return {
    detail: capped ? text.slice(0, detailLimit) : text,
    detailTruncated: capped || truncated,
  }
}

function durationOf(time: unknown): { readonly duration?: number } {
  const value = asRecord(time)
  if (value === undefined) return {}
  const start = millisOf(value["ran"]) ?? millisOf(value["created"])
  const end = millisOf(value["completed"])
  if (start === undefined || end === undefined || end < start) return {}
  return { duration: end - start }
}

function changesOf(files: unknown): ReadonlyArray<TranscriptChange> {
  if (!Array.isArray(files)) return []
  return files.flatMap((entry) => {
    const file = asRecord(entry)
    const path = stringOf(file?.["file"])
    if (file === undefined || path === undefined) return []
    return [
      {
        file: path,
        additions: countOf(file["additions"]),
        deletions: countOf(file["deletions"]),
        status: file["status"] === "added" || file["status"] === "deleted" ? file["status"] : "modified",
      },
    ]
  })
}

interface TranscriptTurn {
  /** Stable across stream updates: the prompt's id, or the first row's. */
  readonly key: string
  readonly prompt?: PromptRow
  /** Everything the turn produced behind the fold, in order, answer excluded. */
  readonly work: ReadonlyArray<TranscriptRow>
  readonly reply?: ReplyRow
  /** The turn is still producing: a running tool or a streaming answer. */
  readonly live: boolean
  readonly at?: number
  /** Wall clock from the prompt to the turn's last message, once it has settled. */
  readonly duration?: number
}

interface DraftTurn {
  readonly prompt?: PromptRow
  readonly rows: Array<TranscriptRow>
}

/** Groups rows into turns: one prompt, the work it caused, and the answer (the turn's last reply). */
export function turnsOf(rows: ReadonlyArray<TranscriptRow>): ReadonlyArray<TranscriptTurn> {
  const turns: Array<DraftTurn> = []
  let current: DraftTurn | undefined
  for (const row of rows) {
    if (row.kind === "prompt") {
      current = { prompt: row, rows: [] }
      turns.push(current)
      continue
    }
    if (current === undefined) {
      current = { rows: [] }
      turns.push(current)
    }
    current.rows.push(row)
  }
  return turns.map(finishTurn)
}

function finishTurn(turn: DraftTurn): TranscriptTurn {
  const last = turn.rows[turn.rows.length - 1]
  const reply = last?.kind === "reply" ? last : undefined
  const work = reply === undefined ? turn.rows : turn.rows.slice(0, -1)
  const live = reply?.streaming === true || work.some(isLiveTool)
  const first = work.find((row) => row.kind !== "gap")
  const at = atOf(turn.prompt) ?? atOf(first) ?? atOf(reply)
  const startedAt = atOf(turn.prompt) ?? atOf(first)
  const endedAt = atOf(last)
  const duration =
    live || startedAt === undefined || endedAt === undefined || endedAt < startedAt ? undefined : endedAt - startedAt
  return {
    key: turn.prompt?.id ?? work[0]?.id ?? reply?.id ?? "turn",
    ...(turn.prompt === undefined ? {} : { prompt: turn.prompt }),
    work,
    ...(reply === undefined ? {} : { reply }),
    live,
    ...(at === undefined ? {} : { at }),
    ...(duration === undefined ? {} : { duration }),
  }
}

/** A row's instant, when it has one: a gap marker records a hole, not a time. */
function atOf(row: TranscriptRow | PromptRow | undefined): number | undefined {
  return row === undefined || row.kind === "gap" ? undefined : row.at
}

function isLiveTool(row: TranscriptRow): boolean {
  return row.kind === "tool" && (row.state === "running" || row.state === "streaming")
}

/** The fold line: what the turn did, in the present tense while it is live. Empty when there was no work. */
export function foldSummary(work: ReadonlyArray<TranscriptRow>, live: boolean): string | undefined {
  const tools = work.filter((row): row is ToolRow => row.kind === "tool")
  const group = (names: ReadonlyArray<string>) => tools.filter((row) => names.includes(row.name))
  const counted = [
    "read",
    "edit",
    "write",
    "patch",
    "shell",
    "glob",
    "grep",
    "websearch",
    "webfetch",
    "subagent",
    "workflow",
  ]
  const parts = [
    tally(group(["read"]), live ? "Reading" : "Read", "file", true),
    tally(group(["edit", "write", "patch"]), live ? "Editing" : "Edited", "file", true),
    tally(group(["shell"]), live ? "Running" : "Ran", "command", false),
    tally(group(["glob", "grep", "websearch"]), "Searched", "time", false),
    tally(group(["webfetch"]), live ? "Fetching" : "Fetched", "page", true),
    tally(group(["subagent", "workflow"]), live ? "Running" : "Ran", "subagent", false),
    // Other work, such as a question or an MCP tool, still counts toward the fold line.
    tally(
      tools.filter((row) => !counted.includes(row.name)),
      live ? "Using" : "Used",
      "tool",
      false,
    ),
  ].filter((part): part is string => part !== undefined)
  return parts.length === 0 ? undefined : parts.join(" · ")
}

/** 'Read 3 files' / 'Ran a command' / 'Searched twice'; nothing at zero. */
function tally(rows: ReadonlyArray<ToolRow>, verb: string, noun: string, files: boolean): string | undefined {
  const size = files ? new Set(rows.map((row) => row.target ?? row.id)).size : rows.length
  if (size === 0) return undefined
  if (noun === "time") return size === 1 ? verb : size === 2 ? `${verb} twice` : `${verb} ${size} times`
  return `${verb} ${size === 1 ? `a ${noun}` : `${size} ${noun}s`}`
}

const day = 86_400_000

/** 'Today 14:32', 'Yesterday 09:04', or the date — the transcript's time spine. */
export function dayStamp(at: number, now: number = Date.now()): string {
  const time = new Date(at)
  const clock = `${pad(time.getHours())}:${pad(time.getMinutes())}`
  const yesterday = new Date(now - day)
  if (sameDay(time, new Date(now))) return `Today ${clock}`
  if (sameDay(time, yesterday)) return `Yesterday ${clock}`
  return `${time.getFullYear()}-${pad(time.getMonth() + 1)}-${pad(time.getDate())} ${clock}`
}

function dayKey(at: number): string {
  const time = new Date(at)
  return `${time.getFullYear()}-${time.getMonth()}-${time.getDate()}`
}

function sameDay(left: Date, right: Date): boolean {
  return (
    left.getFullYear() === right.getFullYear() &&
    left.getMonth() === right.getMonth() &&
    left.getDate() === right.getDate()
  )
}

function pad(value: number): string {
  return String(value).padStart(2, "0")
}

/** A step's duration, in the sizes a phone can read at a glance. */
export function durationLabel(millis: number): string {
  if (millis < 1_000) return `${Math.max(1, Math.round(millis / 100) * 100)}ms`
  if (millis < 60_000) return `${(millis / 1_000).toFixed(millis < 10_000 ? 1 : 0)}s`
  const minutes = Math.floor(millis / 60_000)
  const seconds = Math.round((millis % 60_000) / 1_000)
  return `${minutes}m ${pad(seconds)}s`
}

interface ScrollMetrics {
  readonly offset: number
  readonly viewport: number
  readonly content: number
}

/** How close to the bottom still counts as "reading the newest work". */
export const bottomThreshold = 48

export function isAtBottom(metrics: ScrollMetrics, threshold: number = bottomThreshold): boolean {
  return metrics.content - metrics.viewport - metrics.offset <= threshold
}

/**
 * Where the scroller belongs after the content grew. A reader at the bottom follows new work;
 * a reader who scrolled up keeps their distance. Anchoring is manual: the native prop is not dependable across targets.
 */
export function anchoredOffset(metrics: ScrollMetrics, content: number): number {
  if (isAtBottom(metrics)) return Math.max(0, content - metrics.viewport)
  const grew = content - metrics.content
  return Math.max(0, Math.min(metrics.offset + grew, Math.max(0, content - metrics.viewport)))
}

interface TranscriptProps {
  /** The reader's rows, from `rowsOf`. */
  readonly rows: ReadonlyArray<TranscriptRow>
  /** Whether the session is running, so its last turn starts unfolded. */
  readonly running?: boolean
  /** Opens the changes screen for a file a tool touched. */
  readonly onOpenFile?: (file: string) => void
}

export function Transcript(props: TranscriptProps) {
  const theme = useTheme()
  const turns = turnsOf(props.rows)
  const [overrides, setOverrides] = useState<Readonly<Record<string, boolean>>>({})
  const [following, setFollowing] = useState(true)
  const [viewport, setViewport] = useState<number>()
  const metrics = useRef<ScrollMetrics>({ content: 0, offset: 0, viewport: 0 })
  const scroller = useRef<ScrollView | null>(null)

  // The measured height is passed to the scroller as a number rather than left
  // to `flex: 1` alone: a flex-only scroller with no height has been reported
  // not to scroll at all on the web target, and a transcript that cannot scroll
  // is worse than one that lays out a frame late.
  const onLayout = (event: LayoutChangeEvent) => {
    const height = event.nativeEvent.layout.height
    setViewport((previous) => (previous === height ? previous : height))
    metrics.current = { ...metrics.current, viewport: height }
  }

  const onScroll = (event: NativeSyntheticEvent<NativeScrollEvent>) => {
    const { contentOffset, layoutMeasurement, contentSize } = event.nativeEvent
    const next = { content: contentSize.height, offset: contentOffset.y, viewport: layoutMeasurement.height }
    metrics.current = next
    const atBottom = isAtBottom(next)
    setFollowing((previous) => (previous === atBottom ? previous : atBottom))
  }

  const onContentSizeChange = (_width: number, height: number) => {
    const previous = metrics.current
    const offset = anchoredOffset(previous, height)
    metrics.current = { content: height, offset, viewport: previous.viewport }
    if (isAtBottom(previous)) scroller.current?.scrollToEnd({ animated: false })
    else scroller.current?.scrollTo({ animated: false, y: offset })
  }

  const jumpToLatest = () => {
    setFollowing(true)
    scroller.current?.scrollToEnd({ animated: true })
  }

  const toggle = (key: string, open: boolean) => {
    setOverrides((previous) => ({ ...previous, [key]: !open }))
  }

  const now = Date.now()

  return (
    <View style={{ flex: 1 }}>
      <View onLayout={onLayout} style={{ flex: 1 }}>
        <ScrollView
          contentContainerStyle={{
            alignSelf: "center",
            gap: theme.space.xs,
            justifyContent: "flex-end",
            flexGrow: 1,
            maxWidth: 896,
            paddingBottom: theme.space.xxxl,
            paddingHorizontal: theme.space.lg,
            paddingTop: theme.space.md,
            width: "100%",
          }}
          keyboardDismissMode="interactive"
          onContentSizeChange={onContentSizeChange}
          onScroll={onScroll}
          ref={scroller}
          scrollEventThrottle={16}
          style={viewport === undefined ? { flex: 1 } : { height: viewport }}
        >
          {turns.map((turn, index) => {
            const stamp = turn.at === undefined ? undefined : dayStamp(turn.at, now)
            const previous = turns[index - 1]
            const showStamp =
              stamp !== undefined && (previous?.at === undefined || dayKey(previous.at) !== dayKey(turn.at ?? now))
            const open = overrides[turn.key] ?? (turn.live || (props.running === true && index === turns.length - 1))
            return (
              <View key={turn.key} style={{ gap: theme.space.xs }}>
                {showStamp ? <DayPill label={stamp} /> : null}
                {turn.prompt === undefined ? null : <PromptBubble row={turn.prompt} />}
                {turn.work.length === 0 ? null : (
                  <FoldLine
                    open={open}
                    summary={foldSummary(turn.work, turn.live) ?? "Thought"}
                    live={turn.live}
                    duration={turn.duration}
                    onToggle={() => toggle(turn.key, open)}
                  />
                )}
                {open ? turn.work.map((row) => <WorkRow key={row.id} row={row} onOpenFile={props.onOpenFile} />) : null}
                {turn.reply === undefined ? null : <ReplyBlock row={turn.reply} />}
              </View>
            )
          })}
        </ScrollView>
      </View>
      {following ? null : (
        <View pointerEvents="box-none" style={{ bottom: theme.space.lg, left: 0, position: "absolute", right: 0 }}>
          <View style={{ alignItems: "center" }}>
            <JumpToLatest onPress={jumpToLatest} />
          </View>
        </View>
      )}
    </View>
  )
}

function DayPill(props: { readonly label: string }) {
  const theme = useTheme()
  return (
    <View style={{ alignItems: "center", paddingBottom: theme.space.sm, paddingTop: theme.space.lg }}>
      <View
        style={{
          backgroundColor: theme.background.raised,
          borderRadius: theme.radius.pill,
          paddingHorizontal: theme.space.md,
          paddingVertical: theme.space.xs,
        }}
      >
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>{props.label}</Text>
      </View>
    </View>
  )
}

/** The reader's own words, right-aligned in a raised bubble. Selection fill is reserved for chosen or hovered rows. */
function PromptBubble(props: { readonly row: PromptRow }) {
  const theme = useTheme()
  const [expanded, setExpanded] = useState(false)
  // React Native cannot measure lines before paint, so a long paste is clamped by length; line count would need a second layout pass.
  const long = props.row.text.length > 480
  return (
    <View style={{ alignItems: "flex-end" }}>
      <View
        style={{
          backgroundColor: theme.background.bubble,
          borderRadius: theme.radius.xl,
          maxWidth: "85%",
          paddingHorizontal: theme.space.md,
          paddingVertical: theme.space.sm,
        }}
      >
        <Text
          numberOfLines={!expanded && long ? 6 : undefined}
          style={{
            color: theme.text.primary,
            fontSize: theme.type.size.lg,
            // Set as prose, not at the tighter leading of a tool row.
            lineHeight: theme.type.size.lg * theme.type.lineHeight.prose,
          }}
        >
          {props.row.text}
        </Text>
        {!long ? null : (
          <Pressable
            accessibilityRole="button"
            onPress={() => setExpanded((value) => !value)}
            style={{ minHeight: 44, justifyContent: "center" }}
          >
            <Text style={{ color: theme.text.link, fontSize: theme.type.size.sm }}>
              {expanded ? "Show less" : "Show more"}
            </Text>
          </Pressable>
        )}
      </View>
    </View>
  )
}

/** The answer, full width and unbubbled. */
function ReplyBlock(props: { readonly row: ReplyRow }) {
  const theme = useTheme()
  return (
    <View style={{ flexDirection: "row", gap: theme.space.xxs }}>
      <Text
        style={{
          color: theme.text.primary,
          flexShrink: 1,
          fontSize: theme.type.size.lg,
          lineHeight: theme.type.size.lg * theme.type.lineHeight.prose,
        }}
      >
        {props.row.text}
      </Text>
      {props.row.streaming ? (
        <Text
          accessibilityElementsHidden
          importantForAccessibility="no"
          style={{ color: theme.accent.color, fontSize: theme.type.size.lg }}
        >
          ▍
        </Text>
      ) : null}
    </View>
  )
}

/** One fold line per turn: the receipt for the agent's work. Collapsed, the work leaves the tree entirely. */
function FoldLine(props: {
  readonly open: boolean
  readonly summary: string
  readonly live: boolean
  readonly duration?: number
  readonly onToggle: () => void
}) {
  const theme = useTheme()
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ expanded: props.open }}
      onPress={props.onToggle}
      style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, minHeight: 44 }}
    >
      <Text
        accessibilityElementsHidden
        importantForAccessibility="no"
        style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}
      >
        {props.open ? "▾" : "▸"}
      </Text>
      <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.lg }}>{props.summary}</Text>
      {props.live ? (
        <Text
          style={{ color: theme.status.working, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}
        >
          Working…
        </Text>
      ) : props.duration === undefined ? null : (
        <Text style={{ color: theme.text.faint, fontSize: theme.type.size.xs }}>{durationLabel(props.duration)}</Text>
      )}
    </Pressable>
  )
}

function WorkRow(props: { readonly row: TranscriptRow; readonly onOpenFile?: (file: string) => void }) {
  if (props.row.kind === "tool") return <ToolLine row={props.row} onOpenFile={props.onOpenFile} />
  if (props.row.kind === "thinking") return <ThinkingLine row={props.row} />
  if (props.row.kind === "note") return <NoteLine row={props.row} />
  if (props.row.kind === "gap") return <GapLine row={props.row} />
  // A reply is the turn's answer and never lands in the fold, and a prompt
  // starts a turn; both are rendered by the turn itself.
  return null
}

function ThinkingLine(props: { readonly row: ThinkingRow }) {
  const theme = useTheme()
  const [open, setOpen] = useState(false)
  return (
    <View>
      <Pressable
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        onPress={() => setOpen((value) => !value)}
        style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, minHeight: 44 }}
      >
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.md }}>{open ? "▾" : "▸"}</Text>
        <Text style={{ color: theme.text.muted, fontSize: theme.type.size.md }}>Thought</Text>
      </Pressable>
      {open ? (
        <Text
          style={{
            borderLeftColor: theme.border.subtle,
            borderLeftWidth: 2,
            color: theme.text.muted,
            fontSize: theme.type.size.sm,
            lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
            marginLeft: theme.space.sm,
            paddingLeft: theme.space.md,
          }}
        >
          {props.row.text}
        </Text>
      ) : null}
    </View>
  )
}

/** A tool call on one line: state glyph, verb and target. The raw output stays behind the expander. */
function ToolLine(props: { readonly row: ToolRow; readonly onOpenFile?: (file: string) => void }) {
  const theme = useTheme()
  const [open, setOpen] = useState(false)
  const row = props.row
  const glyph = toolGlyph(row.state)
  const color = toolColor(theme, row.state)
  const expandable = row.detail !== undefined
  return (
    <View style={{ gap: theme.space.xs }}>
      <Pressable
        accessibilityLabel={`${row.verb}${row.target === undefined ? "" : ` ${row.target}`}, ${toolStateLabel(row.state)}`}
        accessibilityRole={expandable ? "button" : undefined}
        accessibilityState={expandable ? { expanded: open } : undefined}
        disabled={!expandable}
        onPress={() => setOpen((value) => !value)}
        style={{ alignItems: "flex-start", flexDirection: "row", gap: theme.space.sm, minHeight: 44 }}
      >
        <Text
          accessibilityElementsHidden
          importantForAccessibility="no"
          style={{ color, fontSize: theme.type.size.md }}
        >
          {glyph}
        </Text>
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.lg }}>{row.verb}</Text>
        {row.target === undefined ? null : (
          <Text numberOfLines={1} style={{ color: theme.text.muted, flexShrink: 1, fontSize: theme.type.size.md }}>
            {row.target}
          </Text>
        )}
        {row.background === true ? (
          <Text style={{ color: theme.text.muted, fontSize: theme.type.size.xs }}>background</Text>
        ) : null}
        {row.duration === undefined ? null : (
          <Text style={{ color: theme.text.faint, fontSize: theme.type.size.xs }}>{durationLabel(row.duration)}</Text>
        )}
      </Pressable>
      {open && row.detail !== undefined ? (
        <View style={{ gap: theme.space.xs, paddingLeft: theme.space.lg }}>
          <Text
            style={{
              backgroundColor: theme.background.inset,
              borderRadius: theme.radius.sm,
              color: theme.text.secondary,
              fontSize: theme.type.size.sm,
              lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
              // Tighter vertical step than horizontal.
              paddingHorizontal: theme.space.smMid,
              paddingVertical: theme.space.sm,
            }}
          >
            {row.detail}
          </Text>
          {row.detailTruncated === true ? (
            <Text style={{ color: theme.text.faint, fontSize: theme.type.size.xs }}>
              Showing the first {detailLimit.toLocaleString()} characters
            </Text>
          ) : null}
        </View>
      ) : null}
      {row.changes.length === 0 ? null : (
        <View style={{ gap: theme.space.xxs, paddingLeft: theme.space.lg }}>
          {row.changes.map((change) => (
            <ChangeLine key={change.file} change={change} onPress={props.onOpenFile} />
          ))}
        </View>
      )}
    </View>
  )
}

/** One changed file. The counts carry `+`/`-` glyphs as well as colour. */
function ChangeLine(props: { readonly change: TranscriptChange; readonly onPress?: (file: string) => void }) {
  const theme = useTheme()
  const body = (
    <View style={{ alignItems: "center", flexDirection: "row", gap: theme.space.sm, minHeight: 44 }}>
      <Text numberOfLines={1} style={{ color: theme.text.secondary, flexShrink: 1, fontSize: theme.type.size.sm }}>
        {props.change.file}
      </Text>
      <Text style={{ color: theme.diff.added.text, fontSize: theme.type.size.xs }}>+{props.change.additions}</Text>
      <Text style={{ color: theme.diff.removed.text, fontSize: theme.type.size.xs }}>-{props.change.deletions}</Text>
    </View>
  )
  if (props.onPress === undefined) return body
  return (
    <Pressable
      accessibilityLabel={`${props.change.file}, ${props.change.additions} added, ${props.change.deletions} removed`}
      accessibilityRole="button"
      onPress={() => props.onPress?.(props.change.file)}
    >
      {body}
    </Pressable>
  )
}

function NoteLine(props: { readonly row: NoteRow }) {
  const theme = useTheme()
  const color = props.row.tone === "info" ? theme.text.muted : theme.feedback[props.row.tone].text
  return (
    <Text
      style={{
        borderLeftColor: color,
        borderLeftWidth: 2,
        color,
        fontSize: theme.type.size.sm,
        lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
        marginLeft: theme.space.sm,
        paddingLeft: theme.space.md,
      }}
    >
      {props.row.text}
    </Text>
  )
}

/** A hole in the stream. Not a quiet divider, since a hole that looks like a space reads as continuity. */
function GapLine(props: { readonly row: GapRow }) {
  const theme = useTheme()
  const feedback = theme.feedback.warning
  return (
    <View
      accessibilityRole="alert"
      style={{
        backgroundColor: feedback.background,
        borderColor: feedback.border,
        borderRadius: theme.radius.sm,
        borderWidth: 1,
        gap: theme.space.xxs,
        padding: theme.space.sm,
      }}
    >
      <Text style={{ color: feedback.text, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.semibold }}>
        Not continuous here
      </Text>
      <Text style={{ color: feedback.text, fontSize: theme.type.size.sm }}>{gapReasonText(props.row.reason)}</Text>
    </View>
  )
}

export function gapReasonText(reason: TranscriptGapReason): string {
  if (reason === "anchor_unavailable")
    return "The machine could not replay from where you left off, so work between these points was never delivered."
  if (reason === "queue_overflow")
    return "The stream dropped frames faster than this device could take them, so work between these points was never delivered."
  if (reason === "machine_restarted")
    return "The machine's connector restarted and lost its live state, so work between these points was never delivered."
  return "This client could not fill everything between these points, so work here was never delivered."
}

function JumpToLatest(props: { readonly onPress: () => void }) {
  const theme = useTheme()
  return (
    <Pressable
      accessibilityLabel="Jump to the newest message"
      accessibilityRole="button"
      onPress={props.onPress}
      style={{
        backgroundColor: theme.background.inverse,
        borderRadius: theme.radius.pill,
        elevation: theme.elevation.raised.elevation,
        justifyContent: "center",
        minHeight: 44,
        paddingHorizontal: theme.space.lg,
        shadowColor: theme.elevation.raised.color,
        shadowOffset: { height: theme.elevation.raised.offset.y, width: theme.elevation.raised.offset.x },
        shadowOpacity: theme.elevation.raised.opacity,
        shadowRadius: theme.elevation.raised.radius,
      }}
    >
      <Text style={{ color: theme.text.inverse, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.medium }}>
        Jump to latest
      </Text>
    </Pressable>
  )
}

function toolGlyph(state: ToolState): string {
  if (state === "completed") return "✓"
  if (state === "error") return "✕"
  if (state === "running") return "◐"
  return "◌"
}

function toolColor(theme: Theme, state: ToolState): string {
  if (state === "completed") return theme.status.done
  if (state === "error") return theme.feedback.danger.text
  return theme.status.working
}

function toolStateLabel(state: ToolState): string {
  if (state === "completed") return "completed"
  if (state === "error") return "failed"
  if (state === "running") return "running"
  return "waiting"
}

/** Epoch millis for a wire instant, which may arrive encoded or already decoded as a DateTime. */
function millisOf(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value)) return value
  return DateTime.isDateTime(value) ? DateTime.toEpochMillis(value) : undefined
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined
}

function stringOf(value: unknown): string | undefined {
  return typeof value === "string" && value !== "" ? value : undefined
}

function firstString(value: unknown): string | undefined {
  if (!Array.isArray(value)) return undefined
  for (const item of value) {
    const text = stringOf(asRecord(item)?.["question"])
    if (text !== undefined) return text
  }
  return undefined
}

function countOf(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0
}
