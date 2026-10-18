import { Plugin } from "@supercode/plugin/tui"
import type { VcsInfo } from "@supercode/client"
import type { ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, createResource, createSignal, For, Show } from "solid-js"
import { Locale } from "../../util/locale"
import { stringWidth } from "../../util/string-width"

export const ROUTE = "supercode.review"

type ReviewLine = {
  readonly kind: "add" | "remove" | "context" | "hunk" | "meta"
  readonly text: string
  /** File line the patch row maps to; removed rows carry the old-file line. */
  readonly line?: number
}

type ReviewComment = {
  readonly file: string
  /** Row range inside the file's patch. */
  readonly start: number
  readonly end: number
  /** File lines the range maps to, for the prompt text. */
  readonly line?: number
  readonly endLine?: number
  readonly removed: boolean
  readonly text: string
}

type ReviewFile = {
  readonly file: string
  readonly patch?: string
  readonly additions: number
  readonly deletions: number
  readonly status: string
}

type ReviewScope = "turn" | "session"

const CONTEXT_LINES = 12

/** Both modalities: the newest turn alone, or every turn the session ran. */
export function diffInput(input: {
  sessionID: string
  scope: ReviewScope
  messages: readonly { id: string; type: string }[]
}) {
  if (input.scope === "turn") return { sessionID: input.sessionID, context: CONTEXT_LINES }
  const users = input.messages.filter((message) => message.type === "user")
  const first = users[0]
  const last = users[users.length - 1]
  if (!first || !last) return undefined
  return { sessionID: input.sessionID, from: first.id, to: last.id, context: CONTEXT_LINES }
}

/** One row per patch line so the review cursor and the scroll position share an index. */
export function patchLines(patch: string): ReviewLine[] {
  const lines: ReviewLine[] = []
  let oldLine = 0
  let newLine = 0
  for (const raw of patch.split("\n")) {
    if (raw.startsWith("@@")) {
      const match = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(raw)
      if (match) {
        oldLine = Number(match[1])
        newLine = Number(match[2])
      }
      lines.push({ kind: "hunk", text: raw })
      continue
    }
    if (raw.startsWith("+++") || raw.startsWith("---") || raw.startsWith("diff --git") || raw.startsWith("index ")) {
      lines.push({ kind: "meta", text: raw })
      continue
    }
    if (raw.startsWith("+")) {
      lines.push({ kind: "add", text: raw.slice(1), line: newLine })
      newLine += 1
      continue
    }
    if (raw.startsWith("-")) {
      lines.push({ kind: "remove", text: raw.slice(1), line: oldLine })
      oldLine += 1
      continue
    }
    if (raw.startsWith(" ")) {
      lines.push({ kind: "context", text: raw.slice(1), line: newLine })
      oldLine += 1
      newLine += 1
    }
  }
  return lines
}

/** Rows a comment can anchor to: hunk headers and patch metadata are skipped. */
export function commentableLines(lines: readonly ReviewLine[]) {
  return lines.flatMap((line, index) =>
    line.kind === "add" || line.kind === "remove" || line.kind === "context" ? [index] : [],
  )
}

export function reviewPrompt(comments: readonly ReviewComment[]) {
  const body = comments
    .map((comment) => {
      const range = comment.endLine !== undefined && comment.endLine !== comment.line ? `-${comment.endLine}` : ""
      const where =
        comment.line === undefined ? "" : `:${comment.line}${range}${comment.removed ? " (removed line)" : ""}`
      return `- ${comment.file}${where} — ${comment.text}`
    })
    .join("\n")
  return ["Review comments on this turn's changes:", "", body, "", "Fix or remove what these comments point at."].join(
    "\n",
  )
}

/**
 * Snapshots only capture inside a Git repository, so an empty diff means either
 * no changes or nothing to compare. Say which instead of claiming there are none.
 */
export function emptyStateText(scope: ReviewScope, repository: VcsInfo | undefined) {
  if (repository?.provider !== "git") return "This project is not a Git repository, so there is no diff to review."
  return scope === "turn" ? "This turn changed no files." : "This session changed no files."
}

function statusLabel(status: string) {
  if (status === "added") return "added"
  if (status === "deleted") return "deleted"
  return "modified"
}

export function TurnReview(props: { context: Plugin.Context; sessionID: string; onBack: () => void }) {
  const theme = () => props.context.theme
  const dimensions = useTerminalDimensions()
  const [scope, setScope] = createSignal<ReviewScope>("turn")
  const [failure, setFailure] = createSignal<string>()
  const [review] = createResource(
    () => ({ sessionID: props.sessionID, scope: scope() }),
    async (input) => {
      setFailure(undefined)
      const messages = props.context.data.session.message
        .list(input.sessionID)
        .map((message) => ({ id: message.id, type: message.type }))
      const location = props.context.data.session.get(input.sessionID)?.location
      // No repository (or a failed lookup) is a fact about the project, not an error:
      // the empty state explains it instead of failing the review.
      const repository = await props.context.client.vcs
        .get(location ? { location } : undefined)
        .then((result) => result.data)
        .catch(() => undefined)
      const request = diffInput({ sessionID: input.sessionID, scope: input.scope, messages })
      if (!request) return { files: [] as ReviewFile[], repository }
      try {
        const result = await props.context.client.session.diff(request)
        return { files: (result ?? []) as ReviewFile[], repository }
      } catch (error) {
        setFailure(error instanceof Error ? error.message : String(error))
        return { files: [] as ReviewFile[], repository }
      }
    },
  )
  const files = createMemo(() => review()?.files)
  const [fileIndex, setFileIndex] = createSignal(0)
  const [cursor, setCursor] = createSignal(0)
  const [anchor, setAnchor] = createSignal<number>()
  const [comments, setComments] = createSignal<readonly ReviewComment[]>([])
  let scroll: ScrollBoxRenderable | undefined

  const file = createMemo(() => files()?.[fileIndex()])
  const lines = createMemo(() => patchLines(file()?.patch ?? ""))
  const selectable = createMemo(() => commentableLines(lines()))
  const at = () => {
    const list = selectable()
    if (list.length === 0) return undefined
    return list[Math.max(0, Math.min(list.length - 1, cursor()))]
  }
  const selection = createMemo(() => {
    const current = at()
    if (current === undefined) return undefined
    const other =
      anchor() === undefined ? current : selectable()[Math.max(0, Math.min(selectable().length - 1, anchor()!))]
    if (other === undefined) return undefined
    return { start: Math.min(current, other), end: Math.max(current, other) }
  })
  const fileComments = createMemo(() => comments().filter((comment) => comment.file === file()?.file))
  const commentAt = (index: number | undefined) =>
    index === undefined ? undefined : fileComments().find((comment) => comment.start <= index && index <= comment.end)

  const ensureVisible = () => {
    const row = at()
    if (row === undefined || !scroll) return
    const height = scroll.viewport.height
    if (row < scroll.scrollTop) scroll.scrollTo(row)
    else if (row >= scroll.scrollTop + height) scroll.scrollTo(row - height + 1)
  }
  const move = (delta: number) => {
    setCursor((value) => Math.max(0, Math.min(Math.max(0, selectable().length - 1), value + delta)))
    requestAnimationFrame(ensureVisible)
  }
  const extend = (delta: number) => {
    const current = at()
    if (current === undefined) return
    setAnchor((value) => value ?? current)
    move(delta)
  }
  const toggleSelection = () => setAnchor((value) => (value === undefined ? at() : undefined))
  const clearSelection = () => setAnchor(undefined)

  const toggleScope = () => {
    setScope((value) => (value === "turn" ? "session" : "turn"))
    setFileIndex(0)
    setCursor(0)
    setAnchor(undefined)
    requestAnimationFrame(() => scroll?.scrollTo(0))
  }

  const setFile = (next: number) => {
    const count = files()?.length ?? 0
    if (count === 0) return
    setFileIndex(Math.max(0, Math.min(count - 1, next)))
    setCursor(0)
    setAnchor(undefined)
    requestAnimationFrame(() => scroll?.scrollTo(0))
  }

  const comment = async () => {
    const range = selection()
    const line = at()
    if (range === undefined || line === undefined) return
    const row = lines()[line]
    if (!row) return
    const text = await props.context.ui.dialog.prompt({
      title: "Review comment",
      placeholder: "What should change here?",
    })
    if (!text) return
    const start = lines()[range.start]?.line
    const end = lines()[range.end]?.line
    setComments((current) => [
      ...current,
      {
        file: file()?.file ?? "",
        start: range.start,
        end: range.end,
        line: start,
        endLine: end,
        removed: row.kind === "remove",
        text,
      },
    ])
    clearSelection()
  }

  const removeComment = () => {
    const range = selection()
    const current = at()
    if (range === undefined || current === undefined) return
    const target = fileComments().find((comment) => comment.start <= current && current <= comment.end)
    if (!target) return
    setComments((current) => current.filter((comment) => comment !== target))
  }

  const send = async () => {
    const list = comments()
    if (list.length === 0) return
    try {
      await props.context.client.session.prompt({
        sessionID: props.sessionID,
        text: reviewPrompt(list),
        files: [],
        agents: [],
      })
      props.context.ui.toast.show({
        message: `Sent ${list.length} review comment${list.length === 1 ? "" : "s"}`,
        variant: "success",
      })
      props.onBack()
    } catch (error) {
      props.context.ui.toast.show({
        message: error instanceof Error ? error.message : String(error),
        variant: "error",
      })
    }
  }

  props.context.keymap.layer(() => ({
    mode: "global",
    priority: 20,
    commands: [
      { bind: "up,k", title: "Previous line", group: "Review", run: () => move(-1) },
      { bind: "down,j", title: "Next line", group: "Review", run: () => move(1) },
      { bind: "shift+up,K", title: "Extend selection up", group: "Review", run: () => extend(-1) },
      { bind: "shift+down,J", title: "Extend selection down", group: "Review", run: () => extend(1) },
      { bind: "v", title: "Start or clear selection", group: "Review", run: toggleSelection },
      { bind: "t", title: "Switch between the last turn and the whole session", group: "Review", run: toggleScope },
      { bind: "c", title: "Comment on the selection", group: "Review", run: () => void comment() },
      { bind: "x", title: "Delete the comment here", group: "Review", run: removeComment },
      { bind: "left,h,page.up", title: "Previous file", group: "Review", run: () => setFile(fileIndex() - 1) },
      { bind: "right,l,page.down", title: "Next file", group: "Review", run: () => setFile(fileIndex() + 1) },
      { bind: "s", title: "Send the review as a new turn", group: "Review", run: () => void send() },
      { bind: "escape", title: "Back", group: "Review", run: props.onBack },
    ],
  }))

  const gutterWidth = createMemo(() => Math.max(3, ...lines().map((line) => stringWidth(String(line.line ?? "")))))
  const lineColor = (line: ReviewLine) => {
    if (line.kind === "add") return theme().diff.text.added
    if (line.kind === "remove") return theme().diff.text.removed
    if (line.kind === "hunk") return theme().diff.text.hunkHeader
    if (line.kind === "meta") return theme().text.muted
    return theme().text.base
  }

  return (
    <box width="100%" height="100%" flexDirection="column">
      <box flexDirection="row" gap={2} flexShrink={0}>
        <text fg={theme().text.base} wrapMode="none">
          Review
        </text>
        <text fg={theme().text.muted} wrapMode="none" truncate>
          {scope() === "turn" ? "last turn" : "whole session"} · {files()?.length ?? 0} file
          {(files()?.length ?? 0) === 1 ? "" : "s"} changed
        </text>
        <Show when={comments().length > 0}>
          <text fg={theme().text.attention} wrapMode="none">
            {comments().length} comment{comments().length === 1 ? "" : "s"}
          </text>
        </Show>
      </box>
      <box flexDirection="row" gap={1} flexShrink={0}>
        <For each={files() ?? []}>
          {(item, index) => (
            <text
              wrapMode="none"
              fg={index() === fileIndex() ? theme().text.base : theme().text.muted}
              onMouseUp={() => setFile(index())}
            >
              {index() === fileIndex() ? "▸ " : "  "}
              {Locale.truncateWidth(
                item.file.split("/").at(-1) ?? item.file,
                Math.max(10, Math.floor(dimensions().width / 4)),
              )}
              <span style={{ fg: theme().diff.text.added }}> +{item.additions}</span>
              <span style={{ fg: theme().diff.text.removed }}> -{item.deletions}</span>
            </text>
          )}
        </For>
      </box>
      <Show when={file()}>
        {(item) => (
          <box flexDirection="row" gap={2} flexShrink={0}>
            <text fg={theme().text.base} wrapMode="none" truncate flexShrink={1}>
              {item().file}
            </text>
            <text fg={theme().text.muted} wrapMode="none" flexShrink={0}>
              {statusLabel(item().status)}
            </text>
          </box>
        )}
      </Show>
      <Show when={failure()}>
        {(value) => (
          <text fg={theme().text.feedback.error.base} wrapMode="none" truncate flexShrink={0}>
            {value()}
          </text>
        )}
      </Show>
      <Show when={files() !== undefined && (files()?.length ?? 0) === 0 && !failure()}>
        <box paddingTop={1}>
          <text fg={theme().text.muted}>{emptyStateText(scope(), review()?.repository)}</text>
        </box>
      </Show>
      <scrollbox
        ref={(value) => (scroll = value)}
        flexGrow={1}
        minHeight={0}
        verticalScrollbarOptions={{
          visible: true,
          trackOptions: { backgroundColor: theme().background.base, foregroundColor: theme().scrollbar.base },
        }}
      >
        <For each={lines()}>
          {(line, index) => {
            const row = () => index()
            const commented = () => fileComments().some((comment) => comment.start <= row() && row() <= comment.end)
            const selected = () => {
              const range = selection()
              return range !== undefined && range.start <= row() && row() <= range.end
            }
            const focused = () => at() === row()
            return (
              <box
                height={1}
                flexDirection="row"
                backgroundColor={
                  focused()
                    ? theme().background.action.primary.focused
                    : selected()
                      ? theme().background.action.secondary.hovered
                      : undefined
                }
                onMouseUp={() => {
                  const position = selectable().indexOf(row())
                  if (position >= 0) setCursor(position)
                }}
              >
                <text wrapMode="none" flexShrink={0} fg={theme().text.attention}>
                  {commented() ? "▌" : " "}
                </text>
                <text wrapMode="none" flexShrink={0} fg={theme().text.muted} width={gutterWidth() + 1}>
                  {line.line === undefined ? " " : String(line.line).padStart(gutterWidth())}
                </text>
                <text wrapMode="none" flexShrink={0} fg={lineColor(line)} width={2}>
                  {line.kind === "add" ? "+" : line.kind === "remove" ? "-" : line.kind === "context" ? " " : ""}
                </text>
                <text wrapMode="none" truncate flexShrink={1} fg={lineColor(line)}>
                  {line.kind === "meta" ? "" : line.text}
                </text>
              </box>
            )
          }}
        </For>
      </scrollbox>
      <Show when={commentAt(at())}>
        {(value) => (
          <text fg={theme().text.attention} wrapMode="none" truncate flexShrink={0}>
            ▌ {value().text}
          </text>
        )}
      </Show>
      <text fg={theme().text.muted} wrapMode="none" truncate flexShrink={0}>
        ↑↓ line · v select · c comment · x clear · ←→ file · t last turn / session · s send review · esc back
      </text>
    </box>
  )
}

export default Plugin.define({
  id: "supercode.review",
  setup(context) {
    context.ui.router.register({
      name: ROUTE,
      render: (input) => {
        const sessionID = typeof input.data?.sessionID === "string" ? input.data.sessionID : undefined
        const returnRoute =
          input.data?.returnRoute && typeof input.data.returnRoute === "object"
            ? (input.data.returnRoute as Parameters<typeof context.ui.router.navigate>[0])
            : undefined
        return (
          <TurnReview
            context={context}
            sessionID={sessionID ?? ""}
            onBack={() => context.ui.router.navigate(returnRoute ?? { type: "home" })}
          />
        )
      },
    })
    context.ui.slot({
      append: "app",
      render: () => {
        context.keymap.layer(() => ({
          mode: "global",
          commands: [
            {
              id: "review.open",
              title: "Review this turn's changes",
              description: "File-by-file diff of the last turn with line comments you can send as a new turn",
              group: "Session",
              palette: true,
              slash: { name: "review" },
              enabled: () => context.ui.router.current().type === "session",
              run() {
                const route = context.ui.router.current()
                if (route.type !== "session") {
                  context.ui.toast.show({ message: "Open a session to review its turn", variant: "warning" })
                  return
                }
                context.ui.router.navigate({
                  type: "plugin",
                  name: ROUTE,
                  data: { sessionID: route.sessionID, returnRoute: { type: "session", sessionID: route.sessionID } },
                })
                context.ui.dialog.clear()
              },
            },
          ],
        }))
        return null
      },
    })
  },
})
