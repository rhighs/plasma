import { createMemo, createSignal, For, Match, Show, Switch } from "solid-js"
import { useRenderer, type JSX } from "@opentui/solid"
import type { SessionMessageAssistantTool, SessionMessageInfo } from "@supercode/client"
import { createSyntaxStyleMemo, useTheme, useThemes } from "../../context/theme"
import { reasoningContent, reasoningSummary } from "../../context/thinking"
import { EntryAnchor, GroupAnchor, visitEntries } from "./anchor-view"
import { groupID } from "./anchors"
import {
  instructionPaths,
  toolCategory,
  type PartRef,
  type SessionEntry,
  type SessionGroup,
  type SessionNode,
  type ToolCategory,
} from "./grouping/session"
import { canonicalToolName } from "../../util/tool-display"
import { summarizeActivity } from "./activity-summary"
import { InlineToolRow, toolDisplay } from "./message-parts"
import { use } from "./render-context"
import { resolvePart } from "./rows"
import { generateThinkingSyntax } from "./thinking-syntax"
import { cellFailed, exploreLabel } from "./tool-cell"
import { GLYPH } from "../../component/progress/format"
import { accent } from "../../component/progress/pipeline-view"
import { pulseAt, useNow } from "../../component/progress/pulse"

/** Rows whose blocked refs are tracked as a pending tail: tool runs and the low-verbosity activity group. */
const carriesPending = (row: SessionGroup): row is SessionGroup & { pending: PartRef[] } =>
  row.kind === "activity" || row.kind === "tools"

/**
 * One summary line for a tool run. A pure exploration run keeps the detailed
 * label ("Read a.ts, b.ts · Searched ..."); every other run counts by category,
 * e.g. "1 read, 2 edits, 1 command" or "3 delegations". Agent names belong to
 * the roster, not to the transcript.
 */
/** Friendly plural for a tool name: "3 commands" beats "3 shells" or "shell ×3". */
const NOUNS: Record<string, [string, string]> = {
  shell: ["command", "commands"],
  read: ["read", "reads"],
  write: ["write", "writes"],
  edit: ["edit", "edits"],
  patch: ["patch", "patches"],
  grep: ["search", "searches"],
  glob: ["find", "finds"],
  webfetch: ["fetch", "fetches"],
  websearch: ["web search", "web searches"],
  subagent: ["delegation", "delegations"],
  skill: ["skill", "skills"],
  question: ["question", "questions"],
  execute: ["code run", "code runs"],
}
const noun = (name: string, count: number) => {
  const [one, many] = NOUNS[name] ?? [name, `${name}s`]
  return count === 1 ? one : many
}

const toolRunLabel = (items: readonly SessionMessageAssistantTool[], fmt: (path: string) => string) => {
  if (items.length > 0 && items.every((part) => toolCategory(part.name) === "exploration"))
    return exploreLabel(items, fmt)
  const counts = new Map<string, number>()
  items.forEach((part) => {
    const name = canonicalToolName(part.name)
    counts.set(name, (counts.get(name) ?? 0) + 1)
  })
  const named = [...counts.entries()]
    .toSorted((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .map(([name, count]) => `${count} ${noun(name, count)}`)
  // One kind of work reads as its own count; a mixed run leads with the total.
  return named.length === 1 ? named[0]! : `${items.length} tools · ${named.join(", ")}`
}

type Renderers = {
  message: (messageID: string) => SessionMessageInfo | undefined
  entry: (entry: SessionEntry, images?: boolean) => JSX.Element
  images: (parts: readonly SessionMessageAssistantTool[]) => JSX.Element
}

type GroupProps = Renderers & {
  node: Extract<SessionNode, { type: "group" }>
  level: number
  completed: boolean
  pending: readonly PartRef[]
  pendingOutside?: boolean
  imagesOutside?: boolean
}

export function SessionGroupView(props: Renderers & { row: SessionGroup }) {
  return (
    <Group
      {...props}
      node={props.row}
      level={0}
      completed={props.row.completed}
      pending={carriesPending(props.row) ? props.row.pending : []}
    />
  )
}

function Group(props: GroupProps) {
  // Keep kind-specific hover/title state isolated during reconciliation.
  return (
    <Show when={props.node.kind} keyed>
      {(kind) => (
        <Switch fallback={<GroupContent {...props} />}>
          <Match when={kind === "activity"}>
            <ActivityGroup {...props} />
          </Match>
          <Match when={kind === "instructions"}>
            <InstructionsGroup {...props} />
          </Match>
        </Switch>
      )}
    </Show>
  )
}

function GroupContent(props: GroupProps) {
  const ctx = use()
  const theme = useTheme()
  const disclosure = useDisclosure(props)
  const id = disclosure.id
  const expanded = disclosure.expanded
  const [hover, setHover] = createSignal(false)
  const entries = createMemo(() => descendants(props.node))
  const refs = createMemo(() =>
    entries().flatMap((entry) => (entry.type === "part" && !isPending(entry, props.pending) ? [entry.ref] : [])),
  )
  const tools = createMemo(() =>
    props.node.kind !== "tools"
      ? []
      : refs().flatMap((ref) => {
          const message = props.message(ref.messageID)
          if (message?.type !== "assistant") return []
          const part = resolvePart(message, ref.partID)
          return part?.type === "tool" ? [part] : []
        }),
  )
  const thoughts = createMemo(() =>
    props.node.kind !== "reasoning"
      ? []
      : refs().flatMap((ref) => {
          const message = props.message(ref.messageID)
          if (message?.type !== "assistant") return []
          const part = resolvePart(message, ref.partID)
          if (part?.type !== "reasoning" || !reasoningContent(part)) return []
          return [{ message, part }]
        }),
  )
  const latest = createMemo((previous: string | null) => {
    const item = thoughts().at(-1)
    if (!item) return previous
    const title = reasoningSummary(reasoningContent(item.part)).title
    if (title) return title
    if (item.part.time?.completed !== undefined || item.message.time.completed !== undefined) return null
    return previous
  }, null)
  const grouped = () => (props.node.kind === "reasoning" ? ctx.thinkingMode() === "hide" : ctx.groupExploration())
  const completed = () =>
    props.node.kind === "reasoning"
      ? props.completed
      : props.completed || (tools().length > 0 && tools().every((part) => part.time.completed !== undefined))
  const label = createMemo(() =>
    props.node.kind === "tools"
      ? toolRunLabel(tools(), ctx.formatPath ?? ((p) => p))
      : exploreLabel(tools(), ctx.formatPath ?? ((p) => p)),
  )
  const animate = () => !completed() && (ctx.config.animations ?? true)
  const now = useNow(animate)
  const pulse = () => pulseAt(now(), animate())
  const failed = () => tools().some(cellFailed)
  const toggle = disclosure.toggle
  const children = (mode: "normal" | "thought" | "tool") => (
    <Children {...props} nodes={props.node.children} mode={mode} />
  )
  // A lone write, edit, command or delegation reads better as its own row: it names the file,
  // the command or the agent, which the roster may not be showing. A lone read keeps its summary.
  const summarized = () =>
    props.node.kind !== "tools" ||
    tools().length > 1 ||
    (tools().length > 0 && tools().every((part) => toolCategory(part.name) === "exploration"))

  return (
    <GroupAnchor groupID={id()} active={props.node.kind !== "reasoning" && grouped() && tools().length > 0}>
      <Show
        when={props.node.kind === "reasoning"}
        fallback={
          <Show when={grouped()} fallback={children("normal")}>
            <Show when={summarized()} fallback={children("normal")}>
              <InlineToolRow
                icon={failed() ? GLYPH.failed : completed() ? "" : pulse()}
                iconColor={completed() || failed() ? undefined : accent(theme)}
                color={hover() ? theme.text.base : theme.text.muted}
                errorColor={theme.text.feedback.error.base}
                failed={failed()}
                complete={true}
                pending={label()}
                onMouseOver={() => setHover(true)}
                onMouseOut={() => setHover(false)}
                onMouseUp={toggle}
              >
                {label()}
              </InlineToolRow>
              <Show when={expanded() && tools().length > 0}>{children("tool")}</Show>
              <Show when={!props.imagesOutside}>{props.images(tools())}</Show>
            </Show>
          </Show>
        }
      >
        <Show when={thoughts().length > 0}>
          <Show when={grouped()} fallback={children("normal")}>
            {/* A finished thought keeps no row; reasoning stays reachable by
                expanding thinking or by a search jump that opens the group. */}
            <Show when={!props.completed}>
              <InlineToolRow
                icon=""
                color={theme.text.base}
                complete={false}
                pending={latest() ? `Thinking: ${latest()}` : "Thinking"}
                spinner
              >
                {latest() ? `Thinking: ${latest()}` : "Thinking"}
              </InlineToolRow>
            </Show>
            <Show when={expanded()}>
              <box>{children("thought")}</box>
            </Show>
          </Show>
        </Show>
      </Show>
      <PendingEntries {...props} entries={entries()} />
    </GroupAnchor>
  )
}

/** Low verbosity: one summary for a run of tools, thoughts and instruction loads. */
function ActivityGroup(props: GroupProps) {
  const theme = useTheme()
  const disclosure = useDisclosure(props)
  const [hover, setHover] = createSignal(false)
  const entries = createMemo(() => descendants(props.node))
  const summary = createMemo(() => summarizeActivity(props.node, props.message, props.pending, props.completed))
  return (
    <GroupAnchor groupID={disclosure.id()} active={summary().label !== ""}>
      <Show when={summary().label}>
        <InlineToolRow
          icon={summary().failed ? "✗" : disclosure.expanded() ? "−" : "+"}
          color={hover() ? theme.text.base : theme.text.muted}
          complete={true}
          pending={summary().label}
          spinner={!disclosure.expanded() && summary().active}
          onMouseOver={() => setHover(true)}
          onMouseOut={() => setHover(false)}
          onMouseUp={disclosure.toggle}
        >
          {summary().label}
        </InlineToolRow>
        <Show when={disclosure.expanded()}>
          <box flexDirection="column" gap={1} marginTop={1}>
            <Children {...props} nodes={props.node.children} mode="normal" />
          </box>
        </Show>
      </Show>
      <PendingEntries {...props} entries={entries()} />
    </GroupAnchor>
  )
}

/** Consecutive instruction loads, summarized by the number of distinct files. */
function InstructionsGroup(props: GroupProps) {
  const theme = useTheme()
  const disclosure = useDisclosure(props)
  const [hover, setHover] = createSignal(false)
  const files = createMemo(
    () =>
      new Set(
        descendants(props.node).flatMap((entry) =>
          entry.type === "message" ? instructionPaths(props.message(entry.messageID)) : [],
        ),
      ).size,
  )
  return (
    <GroupAnchor groupID={disclosure.id()} active={files() > 0}>
      <InlineToolRow
        icon="·"
        color={hover() ? theme.text.base : theme.text.muted}
        complete={true}
        pending=""
        onMouseOver={() => setHover(true)}
        onMouseOut={() => setHover(false)}
        onMouseUp={disclosure.toggle}
      >
        Instructions: {files()} {files() === 1 ? "file" : "files"}
      </InlineToolRow>
      <Show when={disclosure.expanded()}>
        <box flexDirection="column" gap={1} marginTop={1}>
          <Children {...props} nodes={props.node.children} mode="normal" />
        </box>
      </Show>
    </GroupAnchor>
  )
}

function useDisclosure(props: GroupProps) {
  const ctx = use()
  const renderer = useRenderer()
  const id = createMemo(() => groupID(props.node, props.level))
  const expanded = () => {
    const key = id()
    return key ? ctx.groupExpanded(key, props.node.kind) : false
  }
  return {
    id,
    expanded,
    toggle() {
      if (renderer.getSelection()?.getSelectedText()) return
      const key = id()
      if (key) ctx.setGroupExpanded(key, !expanded())
    },
  }
}

function descendants(node: Extract<SessionNode, { type: "group" }>) {
  const result: SessionEntry[] = []
  visitEntries(node.children, (entry) => result.push(entry))
  return result
}

/** Permission-blocked tools stay visible below the root group, even when collapsed. */
function PendingEntries(props: GroupProps & { entries: readonly SessionEntry[] }) {
  return (
    <Show when={!props.pendingOutside}>
      <For each={props.pending}>
        {(ref) => {
          const leaf = createMemo(() =>
            props.entries.find(
              (entry) =>
                entry.type === "part" && entry.ref.messageID === ref.messageID && entry.ref.partID === ref.partID,
            ),
          )
          return <Show when={leaf()}>{(item) => <EntryAnchor entry={item()}>{props.entry(item())}</EntryAnchor>}</Show>
        }}
      </For>
    </Show>
  )
}

function Children(props: GroupProps & { nodes: readonly SessionNode[]; mode: "normal" | "thought" | "tool" }) {
  return (
    <For each={props.nodes}>
      {(node, index) => {
        return (
          <Switch>
            <Match when={node.type === "group" ? node : undefined}>
              {(node) => (
                <Group
                  {...props}
                  node={node()}
                  level={props.level + 1}
                  pendingOutside
                  imagesOutside={props.imagesOutside || props.mode === "tool"}
                  completed={
                    props.completed ||
                    props.nodes
                      .slice(index() + 1)
                      .some((next) => next.type === "group" || !isPending(next.entry, props.pending)) ||
                    (node().kind === "reasoning" && reasoningCompleted(node().children, props.message))
                  }
                />
              )}
            </Match>
            <Match when={node.type === "entry" ? node : undefined}>
              {(node) => (
                <Show when={!isPending(node().entry, props.pending)}>
                  <Show
                    when={props.mode === "thought"}
                    fallback={
                      <EntryAnchor entry={node().entry}>
                        {props.entry(node().entry, props.mode === "tool" ? false : undefined)}
                      </EntryAnchor>
                    }
                  >
                    <ThoughtEntry entry={node().entry} message={props.message} />
                  </Show>
                </Show>
              )}
            </Match>
          </Switch>
        )
      }}
    </For>
  )
}

function ThoughtEntry(props: { entry: SessionEntry; message: Renderers["message"] }) {
  const ctx = use()
  const theme = useTheme()
  const { currentSyntax: syntax } = useThemes()
  const thinkingSyntax = createSyntaxStyleMemo(() => generateThinkingSyntax(syntax(), theme.text.muted))
  const message = createMemo(() => {
    if (props.entry.type !== "part") return
    const item = props.message(props.entry.ref.messageID)
    return item?.type === "assistant" ? item : undefined
  })
  const part = createMemo(() => {
    const item = message()
    if (!item || props.entry.type !== "part") return
    const part = resolvePart(item, props.entry.ref.partID)
    return part?.type === "reasoning" ? part : undefined
  })
  const content = createMemo(() => {
    const item = part()
    return item ? reasoningContent(item) : ""
  })
  return (
    <Show when={content()}>
      <EntryAnchor entry={props.entry} marginTop={1}>
        <box>
          <markdown
            syntaxStyle={thinkingSyntax()}
            content={content()}
            streaming={part()?.time?.completed === undefined && message()?.time.completed === undefined}
            internalBlockMode="top-level"
            conceal={ctx.markdownMode() === "rendered"}
            fg={theme.text.muted}
          />
        </box>
      </EntryAnchor>
    </Show>
  )
}

function isPending(entry: SessionEntry, pending: readonly PartRef[]) {
  return (
    entry.type === "part" &&
    pending.some((ref) => ref.messageID === entry.ref.messageID && ref.partID === entry.ref.partID)
  )
}

function reasoningCompleted(nodes: readonly SessionNode[], message: Renderers["message"]): boolean {
  return nodes.every((node) => {
    if (node.type === "group") return reasoningCompleted(node.children, message)
    if (node.entry.type !== "part") return false
    const item = message(node.entry.ref.messageID)
    if (item?.type !== "assistant") return false
    const part = resolvePart(item, node.entry.ref.partID)
    return part?.type === "reasoning" && part.time?.completed !== undefined
  })
}
