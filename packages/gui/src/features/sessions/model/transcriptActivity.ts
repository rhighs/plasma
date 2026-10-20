import {
  composeToolTitle,
  isAgentTool,
  isEditTool,
  isExecuteTool,
  isReadTool,
  isSearchTool,
  isWeakToolTitle,
} from "../../../integrations/harness/core/preview"
import { leafName } from "../../files/model/fileName"
import { displayPath, pathKey, resolveWorkspacePath } from "../../../shared/lib/paths"
import { INTERRUPT_MESSAGE } from "./inFlight"
import type { Block, ToolPreview } from "./session"
import { allModels } from "./models"
import { supercodeWorkSummary } from "./supercodeToolCall"

export type ToolCallState = "pending" | "accepted" | "rejected"

export type TurnItem =
  | { type: "block"; block: Block }
  | { type: "activity"; blocks: Block[] }
  /** Delegated runs spawned together, kept out of the folding work trail. */
  | { type: "subagents"; blocks: Block[] }

export function needsApproval(block: Block): boolean {
  return !!block.approval && !block.approval.decided
}

/** Statuses a provider uses for a call that did not work. */
export function isFailedStatus(status?: string): boolean {
  const value = status?.toLowerCase() ?? ""
  return value === "failed" || value === "error" || value === "cancelled" || value === "canceled"
}

export function toolCallState(block: Block): ToolCallState {
  const status = block.tool?.status?.toLowerCase() ?? ""
  const decided = block.approval?.decided

  if (decided === "deny") return "rejected"
  if (isFailedStatus(status)) return "rejected"
  if (needsApproval(block)) return "pending"
  if (status === "completed" || status === "success") return "accepted"
  if (block.streaming || status === "in_progress" || status === "pending" || status === "running") {
    return "pending"
  }
  if (decided === "allow" || decided === "cancelled" || !status) {
    return "accepted"
  }
  return "pending"
}

export function toolCallLabel(block: Block, cwd?: string): string {
  const preview = block.tool?.preview
  const path = preview?.path ? displayPath(preview.path, cwd) : preview?.fileName
  return (
    composeToolTitle({
      kind: block.tool?.kind,
      title: block.text || block.tool?.title,
      path,
      query: preview?.query,
      previewKind: preview?.kind,
      cwd,
    }) || "Working"
  )
}

export function isIncompleteTool(block: Block, label: string, state: ToolCallState): boolean {
  if (state !== "pending") return false
  const kind = block.tool?.kind?.toLowerCase()
  if (kind && kind !== "other") return false
  if (block.tool?.preview?.path || block.tool?.preview?.query || block.tool?.preview?.lines?.length) {
    return false
  }
  return !label || isWeakToolTitle(label)
}

export function isHiddenTool(block: Block): boolean {
  if (block.role !== "tool" && block.role !== "approval") return false
  // Harnesses also publish todo mutations as tool calls. The tasks block is the
  // user-facing form, so keep the provider-internal call out of the activity stack.
  if (block.tool?.kind?.toLowerCase() === "tasks") return true
  if (isEditTool(block.tool?.kind, block.text || block.tool?.title, block.tool?.preview)) {
    return false
  }
  const state = toolCallState(block)
  return isIncompleteTool(block, toolCallLabel(block), state)
}

/**
 * A system row the reader must not miss — an error, or the note that a quit
 * cut the turn short. Sessions persisted before the `notice` tag still carry
 * the interrupt's literal text, so it is recognised by content as well.
 */
export function isNoticeBlock(block: Block): boolean {
  return block.role === "system" && (!!block.notice || block.text === INTERRUPT_MESSAGE)
}

/** Turn chrome the trail absorbed: a status ping, not a notice. */
function isStatusStep(block: Block): boolean {
  return block.role === "system" && !block.interjection
}

/**
 * Foldable work: tool calls, thinking, and edits. An edit awaiting approval stays out,
 * and a notice keeps its own row. Status rows join the surrounding work.
 */
export function isActivityBlock(block: Block): boolean {
  if (isThinkingBlock(block)) return true
  if (block.role === "system") {
    return !block.interjection && !isNoticeBlock(block)
  }
  if (block.role !== "tool" && block.role !== "approval") return false
  if (isEditTool(block.tool?.kind, block.text || block.tool?.title, block.tool?.preview) && needsApproval(block)) {
    return false
  }
  return !isHiddenTool(block)
}

/** Reasoning the agent streams while it works. */
export function isThinkingBlock(block: Block): boolean {
  return block.role === "reasoning" && !!block.text.trim()
}

export function isToolBlock(block: Block): boolean {
  return block.role === "tool" || block.role === "approval"
}

/** Assistant prose with something in it. */
export function isProseBlock(block: Block): boolean {
  return block.role === "assistant" && !!block.text.trim()
}

export function hasReadableText(text: string): boolean {
  return /[^\s\p{P}]/u.test(text)
}

/** First paragraph of a folded prose block, stripped to one plain line. */
export function proseSummary(text: string): string {
  const body = text.replace(/```[\s\S]*?(?:```|$)/g, " ")
  const paragraph =
    body
      .split(/\n\s*\n/)
      .map((part) => part.trim())
      .find(Boolean) ?? ""
  return paragraph
    .replace(/^\s{0,3}(?:#{1,6}|>|[-*+]|\d+\.)\s+/gm, "")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__)(.+?)\1/g, "$2")
    .replace(/(\*|_)(.+?)\1/g, "$2")
    .replace(/\s+/g, " ")
    .trim()
}

/** Verb for a write-preview row. Harnesses use past tense, hence the extra forms. */
export function editVerb(label: string): string {
  const word = label.trim().split(/\s+/)[0]?.toLowerCase() ?? ""
  if (/^(delete|deleted|remove|removed)$/.test(word)) return "Delete"
  if (/^(move|moved|rename|renamed)$/.test(word)) return "Move"
  if (/^(create|created|add|added|new)$/.test(word)) return "Create"
  if (/^(write|wrote|writing)$/.test(word)) return "Write"
  return "Edit"
}

export type ToolCallDisplay = {
  action?: string
  target?: string
  fileName: string
  filePath?: string
  isFile: boolean
  /** False when the write preview diffs a different file than `filePath`. */
  previewMatchesFile: boolean
}

/** The opened path derives from the label's target, not `preview.path`, since the two can disagree. */
export function resolveToolCallDisplay(
  label: string,
  preview: ToolPreview | undefined,
  cwd: string | undefined,
): ToolCallDisplay {
  const parts = label.match(/^(Read|Find|Skill|List|Edit|Write)\s+(.+)$/)
  const labelVerb = parts?.[1]
  const labelTarget = parts?.[2]
  // A write preview carries the path itself, so edits get the same verb + file
  // chip as reads rather than falling through to a raw label.
  const writeTarget =
    preview?.kind === "write" ? (preview.path ? displayPath(preview.path, cwd) : preview.fileName) : undefined
  const isFileVerb = (verb: string | undefined) =>
    verb === "Read" || verb === "List" || verb === "Edit" || verb === "Write"
  // A file-verb's captured target is only trustworthy as a path when it
  // looks like one. Harnesses sometimes phrase these in plain English (e.g.
  // "Edit dependency versions"), and treating that phrase itself as a
  // filename both fails to resolve and shoulders out a real path the write
  // preview already has.
  const trustedLabelTarget =
    labelTarget && (!isFileVerb(labelVerb) || !!resolveWorkspacePath(labelTarget, cwd)) ? labelTarget : undefined
  const action =
    labelVerb ??
    (writeTarget ? editVerb(label) : undefined) ??
    (/^read$/i.test(label.trim()) && (preview?.path || preview?.fileName)
      ? "Read"
      : /^find$/i.test(label.trim()) && preview?.query
        ? "Find"
        : /^list$/i.test(label.trim()) && (preview?.path || preview?.fileName)
          ? "List"
          : /^skill$/i.test(label.trim())
            ? "Skill"
            : undefined)
  const target =
    trustedLabelTarget ??
    writeTarget ??
    (action === "Read" || action === "List" || action === "Edit" || action === "Write"
      ? preview?.path
        ? displayPath(preview.path, cwd)
        : preview?.fileName
      : action === "Find"
        ? preview?.query
        : undefined)
  if (!action || !target) {
    return { fileName: "file", isFile: false, previewMatchesFile: true }
  }
  const isFile = action !== "Find" && action !== "Skill"
  const fileName =
    preview?.fileName ||
    target
      .replace(/[/\\]+$/, "")
      .split(/[/\\]/)
      .filter(Boolean)
      .pop() ||
    "file"
  // Resolve from `target`, not `preview.path`, so the file that opens always
  // matches the path the row displays.
  const filePath = resolveWorkspacePath(target, cwd)
  // A write preview's own path can still disagree with `target` (e.g. two
  // files sharing a SKILL.md name). When it does, the preview would render a
  // diff for a file other than the one the row opens, so callers must not
  // show it as this row's diff.
  const hasWritePreviewPath = preview?.kind === "write" && !!preview.path
  const previewPath = hasWritePreviewPath
    ? resolveWorkspacePath(displayPath(preview.path as string, cwd), cwd)
    : undefined
  // A write preview with a path that failed to resolve, or a target that
  // failed to resolve, is not a confirmed match - it is unknown, and an
  // unknown match must not render as if it were one. Only "no write preview
  // path at all" defaults to true, since there is then nothing to disagree.
  const previewMatchesFile = !hasWritePreviewPath
    ? true
    : !!previewPath && !!filePath && pathKey(previewPath) === pathKey(filePath)
  return { action, target, fileName, filePath, isFile, previewMatchesFile }
}

/** User turns, with handoffs and habit updates on their own row. `managed` marks a worker's transcript. */
export function groupTurns(blocks: Block[], managed = false): Block[][] {
  return groupTranscriptTurns(blocks, managed, false)
}

function groupTranscriptTurns(blocks: Block[], managed: boolean, retainCompletionPrompts: boolean): Block[][] {
  const turns: Block[][] = []
  let current: Block[] = []
  for (const block of blocks) {
    // A turn the app wrote to keep an orchestration moving is not a user
    // message. Dropping it here folds the reply into the turn above, so a
    // supervised run reads as one conversation.
    if (block.internal && !managed) {
      if (isAssistantCompletionPrompt(block)) {
        if (current.length > 0) turns.push(current)
        // Assistant replies need a stable turn before their first output arrives.
        // Keep the hidden prompt as its identity and timing, not visible text.
        current = retainCompletionPrompts ? [block] : []
      }
      continue
    }
    if (block.role === "handoff" || block.assistantHabit) {
      if (current.length > 0) turns.push(current)
      turns.push([block])
      current = []
      continue
    }
    if (block.role === "user" && current.length > 0) {
      turns.push(current)
      current = []
    }
    current.push(block)
  }
  if (current.length > 0) turns.push(current)
  return turns
}

/** The hidden turn the app writes when a session an Assistant launched finishes. */
export function isAssistantCompletionPrompt(block: Block): boolean {
  // Older completion deliveries lost their marker but kept the receipt ID.
  return (
    !!block.internal &&
    (!!block.assistantSessionCompletion ||
      (block.role === "user" && !!block.appRequestId?.startsWith("assistant-completion-")))
  )
}

/** A message this long after the one before gets its own day and time. */
const STRETCH_GAP = 60 * 60 * 1000

/** Whether a turn starts a new stretch: the first, a new day or after a break. */
export function opensNewStretch(at: number, previousAt?: number): boolean {
  if (previousAt == null) return true
  return at - previousAt > STRETCH_GAP || new Date(at).toDateString() !== new Date(previousAt).toDateString()
}

/** When the latest run in an Assistant turn started, for measuring the gap after it. */
export function assistantTurnLatestStart(turn: Block[]): number | undefined {
  let latest = turn[0].assistantHabit?.at ?? turn[0].startedAt
  for (const block of turn) {
    if (block.role === "user" && block.startedAt != null && (latest == null || block.startedAt > latest))
      latest = block.startedAt
  }
  return latest
}

/** Assistant chat turns. A completion reply continues the message above it unless a new stretch starts. */
export function groupAssistantChatTurns(blocks: Block[], managed = false): Block[][] {
  const groups: Block[][] = []
  for (const turn of groupAssistantTurns(blocks, managed)) {
    const previous = groups[groups.length - 1]
    const at = turn[0].startedAt
    if (
      previous &&
      !previous[0].assistantHabit &&
      previous[0].role !== "handoff" &&
      isAssistantCompletionPrompt(turn[0]) &&
      (at == null || !opensNewStretch(at, assistantTurnLatestStart(previous)))
    ) {
      previous.push(...turn)
    } else groups.push(turn)
  }
  return groups
}

/** The runs a merged Assistant turn holds, each opened by its own prompt. */
export function assistantTurnRuns(turn: Block[]): Block[][] {
  const runs: Block[][] = []
  turn.forEach((block, index) => {
    if (index === 0 || (isAssistantCompletionPrompt(block) && block.startedAt != null)) runs.push([block])
    else runs[runs.length - 1].push(block)
  })
  return runs
}

/** Follow-ups belong to one conversation burst even when work lands between them. */
export function groupAssistantTurns(blocks: Block[], managed = false): Block[][] {
  const groups: Block[][] = []
  for (const turn of groupTranscriptTurns(blocks, managed, true)) {
    const previous = groups[groups.length - 1]
    if (
      previous?.[0].role === "user" &&
      turn[0].role === "user" &&
      turn[0].sentAt != null &&
      turn[0].startedAt == null
    ) {
      previous.push(...turn)
    } else groups.push([...turn])
  }
  return groups
}

/**
 * Folds runs of tool calls and reasoning into activity groups. Assistant prose stands
 * on its own. A settled turn folds interjections and delegated runs into the trail too.
 */
export function groupTurnItems(blocks: Block[], options?: { settled?: boolean }): TurnItem[] {
  const settled = options?.settled ?? false
  const visible = withoutSupersededInitialThinking(
    blocks.filter((block) => !isIgnoredTurnBlock(block) && !isHiddenTool(block)),
  )
  const items: TurnItem[] = []
  let activity: Block[] = []
  const flush = () => {
    if (activity.length > 0) {
      items.push({ type: "activity", blocks: activity })
    }
    activity = []
  }
  visible.forEach((block) => {
    // Delegated runs keep their own rows while the turn is live. Their row is
    // the one thing in a turn that has to stay put: it is where the user goes
    // to watch, and the trail around it folds and re-folds while the subagent
    // is still going. Once the turn settles they are work like any other call
    // — except one that died: a failed run keeps its own row under the fold,
    // where it opens itself onto the reason rather than folding out of sight.
    if (isSubagentBlock(block) && (!settled || toolCallState(block) === "rejected")) {
      flush()
      const last = items[items.length - 1]
      if (last?.type === "subagents") last.blocks.push(block)
      else items.push({ type: "subagents", blocks: [block] })
      return
    }
    if (isActivityBlock(block) || (settled && !!block.interjection)) {
      activity.push(block)
      return
    }
    flush()
    items.push({ type: "block", block })
  })
  flush()
  return items
}

/**
 * Assistant turns keep their process in the activity trail. Replies after a delivered
 * follow-up stay visible, and work resumed after a yielded reply does not absorb it.
 */
export function groupAssistantTurnItems(
  blocks: Block[],
  options?: { live?: boolean; undeliveredMessageIds?: ReadonlySet<string> },
): TurnItem[] {
  // Read the original order before moving user bubbles above the work. Once
  // the user joins in, hiding subsequent replies makes a delivered message
  // look ignored. Queued or failed messages have not reached the agent yet.
  const followUpReplies = new Set<string>()
  let interactive = false
  for (const block of blocks) {
    if (
      block.role === "user" &&
      block.sentAt != null &&
      block.startedAt == null &&
      !block.internal &&
      !block.draft &&
      !options?.undeliveredMessageIds?.has(block.id)
    )
      interactive = true
    if (interactive && isProseBlock(block)) followUpReplies.add(block.id)
  }
  // Keep the user's messages together above the work, without mutating history.
  const items = groupTurnItems([
    ...blocks.filter((block) => block.role === "user"),
    ...blocks.filter((block) => block.role !== "user"),
  ])
  const start = items.findIndex((item) => item.type !== "block" || item.block.role !== "user")
  if (start < 0) return items
  let end = -1
  const boundary = yieldedAt(items)
  for (let index = start; index < items.length; index += 1) {
    const item = items[index]
    // Status pings after an answer are not new work that should absorb it.
    if (
      item.type !== "block"
        ? item.blocks.some((block) => isToolBlock(block) || isThinkingBlock(block))
        : isToolBlock(item.block) || (options?.live && isProseBlock(item.block))
    )
      end = index
  }
  if (end < start) return items

  const grouped: TurnItem[] = []
  let work: Block[] = []
  const flush = () => {
    if (work.length) grouped.push({ type: "activity", blocks: work })
    work = []
  }
  items.forEach((item, index) => {
    if (
      index >= start &&
      index <= end &&
      !(item.type === "block" && followUpReplies.has(item.block.id)) &&
      // A reply already delivered before background work resumed stays put.
      !(boundary < items.length && index === boundary - 1) &&
      (item.type !== "block" || isProseBlock(item.block) || isToolBlock(item.block))
    ) {
      work.push(...(item.type === "block" ? [item.block] : item.blocks))
    } else {
      flush()
      grouped.push(item)
    }
  })
  flush()
  return grouped
}

/**
 * Some harnesses publish private reasoning before their first assistant text.
 * Keep it around only while that text has not arrived; if a tool starts first,
 * the reasoning belongs to that activity group and remains visible there.
 */
function withoutSupersededInitialThinking(blocks: Block[]): Block[] {
  let start = 0
  while (start < blocks.length && (blocks[start].role === "user" || blocks[start].role === "system")) {
    start += 1
  }

  let end = start
  while (end < blocks.length && isThinkingBlock(blocks[end])) end += 1
  if (end === start) return blocks

  const following = blocks.slice(end)
  const proseIndex = following.findIndex(isProseBlock)
  if (proseIndex < 0) return blocks
  const toolIndex = following.findIndex(isToolBlock)
  if (toolIndex >= 0 && toolIndex < proseIndex) return blocks

  return [...blocks.slice(0, start), ...blocks.slice(end)]
}

/** The leading reasoning-only activity shown before the first response arrives. */
export function initialThinkingIndex(items: TurnItem[]): number {
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index]
    if (item.type === "block" && (item.block.role === "user" || item.block.role === "system")) {
      continue
    }
    if (item.type === "activity" && item.blocks.length > 0 && item.blocks.every(isThinkingBlock)) {
      return index
    }
    return -1
  }
  return -1
}

function isIgnoredTurnBlock(block: Block): boolean {
  // Keep thinking as a step in the group, so a long think does not read as
  // the agent having stalled.
  if (block.role === "reasoning") return !block.text.trim()
  return block.role === "assistant" && !block.text.trim()
}

/** Text the user actually reads: assistant prose, tasks, and plans, not tool chrome. */
export function turnCopyText(blocks: Block[]): string {
  return blocks
    .filter((block) => block.role === "assistant" || block.role === "tasks" || block.role === "plan")
    .map((block) => block.text.replace(/\r\n?/g, "\n").trim())
    .filter(Boolean)
    .join("\n\n")
}

/**
 * The activity group a settled turn hangs its "Worked for" line on: the last
 * one, which sits right above the final answer.
 */
export function lastActivityIndex(items: TurnItem[]): number {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (items[index].type === "activity") return index
  }
  return -1
}

/** True while a tool in this turn is still running or waiting on the user. */
export function activityStillRunning(blocks: Block[]): boolean {
  return blocks.some(
    (block) =>
      (isToolBlock(block) && !isHiddenTool(block) && toolCallState(block) === "pending") || needsApproval(block),
  )
}

export function hasRunningSubagent(blocks: Block[]): boolean {
  return blocks.some((block) => isSubagentBlock(block) && toolCallState(block) === "pending")
}

/** A delegated run: the tool call that spawned a subagent. Calls awaiting approval are excluded. */
export function isSubagentBlock(block: Block): boolean {
  return isToolBlock(block) && !needsApproval(block) && isAgentTool(block.tool?.kind, block.text || block.tool?.title)
}

/** The full brief a run was spawned with. Can be a paragraph, so it belongs in a tooltip. */
export function subagentBrief(block: Block): string {
  const name = block.agentRun?.name?.trim() || (block.text || block.tool?.title || "").trim()
  const stripped = name.replace(/^(?:agent|task|subagent)\b[\s:·-]*/i, "").trim()
  return stripped || "Subagent"
}

/** Past this a name stops being a name and starts being the brief again. */
const MAX_SUBAGENT_NAME = 56

/** A row's name: the brief's first sentence, capped on a word. */
export function subagentName(block: Block): string {
  const brief = subagentBrief(block)
  const sentence = (brief.match(/^[^.!?]*[.!?]?/)?.[0] ?? brief).trim()
  const name = sentence || brief
  if (name.length <= MAX_SUBAGENT_NAME) return name
  const cut = name.slice(0, MAX_SUBAGENT_NAME)
  const space = cut.lastIndexOf(" ")
  const trimmed = space > MAX_SUBAGENT_NAME / 2 ? cut.slice(0, space) : cut
  return `${trimmed.replace(/[\s,;:]+$/, "")}\u2026`
}

export function subagentModelName(block: Block): string | undefined {
  const id = block.agentRun?.model?.trim()
  if (!id || /^(?:auto|default|inherit|unspecified)$/i.test(id)) return undefined
  return allModels().find((model) => model.id === id || model.nativeId === id)?.name ?? id
}

/** A delegated run's report, or the reason it died. Both come from the tool result. */
export function subagentReport(block: Block): string | undefined {
  if (toolCallState(block) === "pending") return undefined
  return block.tool?.detail?.trim() || undefined
}

/** A failed delegated call must stay visible even when the work trail folds. */
export function subagentFailureSummary(blocks: Block[]): string | undefined {
  const failed = blocks.filter(
    (block) =>
      isToolBlock(block) &&
      isAgentTool(block.tool?.kind, block.text || block.tool?.title) &&
      toolCallState(block) === "rejected",
  ).length
  if (failed === 0) return undefined
  return failed === 1 ? "Subagent failed" : `${failed} subagents failed`
}

/** Reads and searches count as one kind, so a grep and the file it found stay one group. */
export type ActivityWorkKind = "research" | "edit" | "run" | "agent" | "other"

/** A work kind, or a group the agent only narrated: a thought, or a note. */
export type ActivityPhaseKind = ActivityWorkKind | "think" | "note"

/**
 * One chunk of a turn: the line the agent wrote before it started ("now I need
 * to find the theme provider"), and the calls that line introduced.
 */
export type ActivityPhase = {
  id: string
  kind: ActivityPhaseKind
  /** The agent's own words for this run, when it wrote some. */
  headline?: Block
  steps: Block[]
}

/** Ties break towards the kind that changed the most: an edit outranks a read. */
const WORK_KIND_ORDER: ActivityWorkKind[] = ["edit", "run", "agent", "research", "other"]

export function toolCategory(block: Block): ActivityWorkKind {
  const kind = block.tool?.kind
  const title = block.text || block.tool?.title
  const preview = block.tool?.preview
  const label = toolCallLabel(block)
  if (isAgentTool(kind, title)) return "agent"
  if (isEditTool(kind, title, preview)) return "edit"
  if (isSearchTool(kind, title, preview)) return "research"
  if (isReadTool(kind, title, preview)) return "research"
  if (/^(?:Edit|Write)\s+\S/i.test(label)) return "edit"
  if (/^(?:Read|List|Find)\b/i.test(label)) return "research"
  if (isExecuteTool(kind, title)) return "run"
  return "other"
}

/** Splits activity into groups. Only the agent's own prose starts a new group. */
export function buildActivityPhases(blocks: Block[]): ActivityPhase[] {
  const phases: ActivityPhase[] = []
  let current: ActivityPhase | undefined
  const counts = new Map<ActivityWorkKind, number>()

  const open = (kind: ActivityPhaseKind, headline?: Block) => {
    current = { id: headline?.id ?? "", kind, headline, steps: [] }
    counts.clear()
    phases.push(current)
    return current
  }

  for (const block of blocks) {
    // Reasoning is a step, never a header. The agent's own words title a
    // group; the thinking behind them belongs inside it, where it reads as
    // working out rather than as another thing the agent said.
    if (isThinkingBlock(block)) {
      if (!current) current = open("think")
      current.steps.push(block)
      if (!current.id) current.id = block.id
      continue
    }
    if (isProseBlock(block)) {
      const narrating = current?.kind === "think" || current?.kind === "note"
      // A line after work has started is the title of what comes next, not a
      // footnote to what just happened.
      if (!current || !narrating) {
        current = open("note", block)
      } else if (!current.headline) {
        // A group that opened on a thought takes the agent's words as its
        // title, keeping the id it already has so the group is not remounted.
        current.headline = block
        current.kind = "note"
      } else {
        current.steps.push(block)
      }
      continue
    }
    // Status rows and interjections are steps, never headlines: a note the
    // turn absorbed joins the group it landed in rather than titling one.
    if (block.role === "system") {
      if (!current) current = open("note")
      current.steps.push(block)
      if (!current.id) current.id = block.id
      continue
    }
    if (!current) current = open(toolCategory(block))
    current.steps.push(block)
    // Count each call once. Rescanning the growing group here makes long
    // tool runs quadratic, including work hidden behind a transcript fold.
    if (isToolBlock(block)) {
      const kind = toolCategory(block)
      counts.set(kind, (counts.get(kind) ?? 0) + 1)
      current.kind = dominantCountedWorkKind(counts) ?? current.kind
    }
    if (!current.id) current.id = block.id
  }

  return phases
}

function dominantWorkKind(steps: Block[]): ActivityWorkKind | undefined {
  const counts = new Map<ActivityWorkKind, number>()
  for (const block of steps) {
    if (!isToolBlock(block)) continue
    const kind = toolCategory(block)
    counts.set(kind, (counts.get(kind) ?? 0) + 1)
  }
  return dominantCountedWorkKind(counts)
}

function dominantCountedWorkKind(counts: ReadonlyMap<ActivityWorkKind, number>): ActivityWorkKind | undefined {
  let best: ActivityWorkKind | undefined
  for (const kind of WORK_KIND_ORDER) {
    const count = counts.get(kind) ?? 0
    if (count > 0 && (!best || count > (counts.get(best) ?? 0))) best = kind
  }
  return best
}

type PhaseTally = {
  /** The kinds of work in the group, in the order the agent first did them. */
  order: ActivityWorkKind[]
  reads: Set<string>
  edits: Set<string>
  searches: number
  runs: number
  /** Commands the agent left running when it yielded, and how many still are. */
  background: number
  backgroundLive: number
  agents: number
  others: number
  /** Interjections the turn absorbed. Status rows count nowhere. */
  notes: number
}

function tallySteps(steps: Block[]): PhaseTally {
  const tally: PhaseTally = {
    order: [],
    reads: new Set(),
    edits: new Set(),
    searches: 0,
    runs: 0,
    background: 0,
    backgroundLive: 0,
    agents: 0,
    others: 0,
    notes: 0,
  }
  for (const block of steps) {
    if (block.interjection) {
      tally.notes += 1
      continue
    }
    if (!isToolBlock(block)) continue
    const kind = block.tool?.kind
    const title = block.text || block.tool?.title
    const preview = block.tool?.preview
    const label = toolCallLabel(block)
    const labelledTarget = label.match(/^(?:Read|List|Edit|Write)\s+(.+)$/i)?.[1]
    const target = preview?.path ?? preview?.fileName ?? labelledTarget ?? block.id
    const category = toolCategory(block)
    if (!tally.order.includes(category)) tally.order.push(category)
    switch (category) {
      case "edit":
        tally.edits.add(target)
        break
      case "agent":
        tally.agents += 1
        break
      case "run":
        // A background row is the same command again, waited on. It says
        // what the wait is, not one more command run.
        if (block.tool?.background) {
          tally.background += 1
          if (toolCallState(block) === "pending") tally.backgroundLive += 1
        } else tally.runs += 1
        break
      case "research":
        if (/^Find\b/i.test(label) || isSearchTool(kind, title, preview)) {
          tally.searches += 1
        } else tally.reads.add(target)
        break
      default:
        tally.others += 1
    }
  }
  return tally
}

function fileLabel(paths: Set<string>): string {
  const [first] = paths
  if (paths.size === 1 && first) return leafName(first) || first
  return `${paths.size} files`
}

/** What the calls of one kind add up to: "Edited 2 files", "Ran 3 commands". */
function workSummary(kind: ActivityWorkKind, tally: PhaseTally, live: boolean): string {
  switch (kind) {
    case "edit":
      return `${live ? "Editing" : "Edited"} ${fileLabel(tally.edits)}`
    case "research":
      if (tally.reads.size > 0 && tally.searches === 0) {
        return `${live ? "Reading" : "Read"} ${fileLabel(tally.reads)}`
      }
      if (tally.reads.size === 0) {
        return live ? "Searching the project" : "Searched the project"
      }
      return live ? "Exploring the project" : "Explored the project"
    case "run":
      if (tally.backgroundLive > 0) return "Running in background"
      if (tally.runs === 0 && tally.background > 0) {
        return "Finished in background"
      }
      return tally.runs === 1
        ? live
          ? "Running a command"
          : "Ran a command"
        : `${live ? "Running" : "Ran"} ${tally.runs} commands`
    case "agent":
      return tally.agents === 1
        ? live
          ? "Running a subagent"
          : "Ran a subagent"
        : `${live ? "Running" : "Ran"} ${tally.agents} subagents`
    default:
      return tally.others === 1
        ? live
          ? "Running a tool"
          : "Ran a tool"
        : `${live ? "Running" : "Ran"} ${tally.others} tools`
  }
}

/** The kind of work the group is in the middle of: its most recent call. */
function currentWorkKind(steps: Block[]): ActivityWorkKind | undefined {
  for (let index = steps.length - 1; index >= 0; index -= 1) {
    if (isToolBlock(steps[index])) return toolCategory(steps[index])
  }
  return undefined
}

/**
 * One clause per work kind. The clause for the call in flight is present tense while live.
 * Absorbed interjections add a trailing "N notes" clause.
 */
export function workSummaryLine(steps: Block[], live = false): string {
  const appSummary = supercodeWorkSummary(steps, live)
  if (appSummary) return appSummary
  const tally = tallySteps(steps)
  const notes = tally.notes === 1 ? "1 note" : tally.notes > 1 ? `${tally.notes} notes` : ""
  if (tally.order.length === 0) {
    if (notes) return notes
    if (steps.length > 0 && steps.every(isStatusStep)) return "Status update"
    return live ? "Thinking" : "Thought"
  }
  const running = live ? currentWorkKind(steps) : undefined
  return [...tally.order.map((kind) => workSummary(kind, tally, kind === running)), ...(notes ? [notes] : [])].join(
    " · ",
  )
}

/** The icon a run of work answers to: whatever it did most of. */
export function workKind(steps: Block[]): ActivityPhaseKind {
  return (
    dominantWorkKind(steps) ??
    (steps.some((block) => block.interjection) || (steps.length > 0 && steps.every(isStatusStep)) ? "note" : "think")
  )
}

/**
 * The group's header: the agent's own line if it wrote one, otherwise what the
 * calls add up to.
 */
export function activityPhaseTitle(phase: ActivityPhase, live = false): string {
  const failure = subagentFailureSummary(phase.steps)
  if (failure) return failure
  if (phase.headline) {
    const summary = proseSummary(phase.headline.text)
    if (hasReadableText(summary)) return summary
    if (!summary) return phase.headline.role === "reasoning" ? "Thinking" : "Working"
  }
  return workSummaryLine(phase.steps, live)
}

/** The span of a turn that folds away once the agent has answered for it. */
export type WorkFold = { start: number; end: number }

/**
 * The span of work a turn can fold away: from the first step up to the last group the agent
 * narrated past. Live interjections stop the fold, and the yielded answer stays visible.
 */
export function foldableWork(items: TurnItem[]): WorkFold | undefined {
  let end = -1
  let answered = false
  for (let index = yieldedAt(items) - 1; index >= 0; index -= 1) {
    const item = items[index]
    if (item.type === "activity") {
      if (answered && isFoldableItem(item)) {
        end = index
        break
      }
      continue
    }
    if (item.type === "block" && isProseBlock(item.block)) answered = true
  }
  if (end < 0) return undefined
  // Only work and the agent's commentary on it fold. A plan, a task list or a
  // call waiting on approval stays where the agent put it.
  let start = end
  while (start > 0 && isFoldableItem(items[start - 1])) start -= 1
  return { start, end }
}

/** Where the fold stops: the first background group under the yielded message, or the turn's end. */
function yieldedAt(items: TurnItem[]): number {
  const index = items.findIndex((item, at) => {
    const before = items[at - 1]
    return (
      item.type === "activity" &&
      item.blocks.some((block) => !!block.tool?.background) &&
      before?.type === "block" &&
      isProseBlock(before.block)
    )
  })
  return index < 0 ? items.length : index
}

function isFoldableItem(item: TurnItem): boolean {
  // A stack of delegated runs is work, so the fold reaches across it and the
  // turn's status line stays at the top. The rows themselves never collapse —
  // the transcript pins them outside the fold's body.
  if (item.type === "subagents") return true
  return item.type === "activity" ? !item.blocks.some(needsApproval) : isProseBlock(item.block)
}

/** Where a turn's work begins, fold or no fold, so the fold line has a stable place from the start. */
export function firstFoldableIndex(items: TurnItem[]): number {
  return items.findIndex(isFoldableItem)
}

/** Every block inside a fold, work and commentary alike. */
export function foldedBlocks(items: TurnItem[], fold: WorkFold): Block[] {
  return items.slice(fold.start, fold.end + 1).flatMap((item) =>
    item.type === "block"
      ? [item.block]
      : // Delegated runs keep their own rows, so they are not part of what
        // the fold summarises.
        item.type === "subagents"
        ? []
        : item.blocks,
  )
}

/** True when a nested scroller should consume this wheel, not the parent. */
export function nestedScrollAbsorbsWheel(
  el: { scrollTop: number; scrollHeight: number; clientHeight: number },
  deltaY: number,
): boolean {
  if (el.scrollHeight <= el.clientHeight + 1) return false
  const atTop = el.scrollTop <= 0
  const atBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 1
  return (deltaY < 0 && !atTop) || (deltaY > 0 && !atBottom)
}
