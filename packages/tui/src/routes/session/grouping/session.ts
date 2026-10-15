import type { SessionMessageAssistant, SessionMessageInfo } from "@supercode/client"
import { canonicalToolName } from "../../../util/tool-display"
import { groupEntries, mergeGroups, splitGroups, type GroupNode } from "./tree"

export type PartRef = {
  messageID: string
  partID: string
}

export type CacheUsage = {
  read: number
  model: SessionMessageAssistant["model"]
}

export type SessionEntry =
  | { type: "message"; messageID: string }
  | { type: "compaction-queued"; inboxID: string }
  | { type: "part"; ref: PartRef }
  | { type: "assistant-footer"; messageID: string }
  | { type: "turn-usage"; messageIDs: string[]; previousCache?: CacheUsage }

export type GroupKind = "activity" | "reasoning" | "tools" | "instructions"
export type SessionNode = GroupNode<SessionEntry, GroupKind>
export type SessionGroup = {
  type: "group"
  children: readonly GroupNode<SessionEntry, GroupKind>[]
  size: number
  completed: boolean
} & (
  | { kind: "reasoning" | "instructions" }
  | { kind: "activity" | "tools"; pending: PartRef[] }
)

/** Experimental transcript detail; undefined selects the default production rules. */
export type Verbosity = "low" | "medium" | "high"
export const defaultVerbosity: Verbosity = "medium"

/** Whether settled reasoning renders a row of its own. */
export type Reasoning = "shown" | "hidden"
export const defaultReasoning: Reasoning = "hidden"

export type SessionRow = SessionEntry | SessionGroup

export type AppendPart =
  | { type: "text" }
  | { type: "reasoning"; time?: { completed?: number } }
  | { type: "tool"; name: string }

export type ProjectionEntry = {
  entry: SessionEntry
  part?: AppendPart
  path?: readonly GroupKind[]
  closesPrevious?: boolean
  /** A terminal step's part closes its own run even when nothing follows it. */
  closesRun?: boolean
}

/** Hydrate a fresh history batch in one pass rather than merging one leaf at a time. */
export function projectEntries(entries: ProjectionEntry[]): SessionRow[] {
  const nodes = groupEntries(entries, (item) => item.path ?? [])
  return nodes.map((node, index) => {
    if (node.type === "entry") return node.entry.entry
    const next = nodes[index + 1]
    const completed =
      (next !== undefined && (next.type === "group" || next.entry.closesPrevious !== false)) ||
      closesRun(node) ||
      (node.kind === "reasoning" &&
        node.children.every(
          (child) =>
            child.type === "entry" &&
            child.entry.part?.type === "reasoning" &&
            child.entry.part.time?.completed !== undefined,
        ))
    return sessionGroup({ ...node, children: node.children.map(unwrap) }, completed)
  })
}

/** Whether the run's last leaf belongs to a step that finished the turn. */
function closesRun(node: Extract<GroupNode<ProjectionEntry, GroupKind>, { type: "group" }>): boolean {
  const last = node.children.at(-1)
  if (!last) return false
  return last.type === "group" ? closesRun(last) : last.entry.closesRun === true
}

function sessionGroup(node: Extract<SessionNode, { type: "group" }>, completed: boolean): SessionGroup {
  if (node.kind === "activity" || node.kind === "tools") return { ...node, kind: node.kind, pending: [], completed }
  return { ...node, kind: node.kind, completed }
}

function unwrap(node: GroupNode<ProjectionEntry, GroupKind>): GroupNode<SessionEntry, GroupKind> {
  if (node.type === "entry") return { ...node, entry: node.entry.entry }
  return { ...node, children: node.children.map(unwrap) }
}

export type ToolCategory = "exploration" | "write" | "edit" | "command" | "delegation"

const toolCategories: ReadonlyArray<[ToolCategory, ReadonlySet<string>]> = [
  ["exploration", new Set(["read", "glob", "grep", "webfetch", "websearch"])],
  ["write", new Set(["write"])],
  ["edit", new Set(["edit", "patch"])],
  ["command", new Set(["shell"])],
  ["delegation", new Set(["subagent"])],
]

/** The summary category a tool joins, by canonical name; tools without one stand alone. */
export function toolCategory(name: string): ToolCategory | undefined {
  const canonical = canonicalToolName(name.toLowerCase())
  return toolCategories.find(([, names]) => names.has(canonical))?.[0]
}

/** Rows whose blocked refs are tracked as a pending tail: tool runs and the low-verbosity activity group. */
const carriesPending = (row: SessionGroup): row is SessionGroup & { pending: PartRef[] } =>
  row.kind === "activity" || row.kind === "tools"

/**
 * Grouping path for an assistant part. Adjacent thoughts group, and every summarizable
 * tool — reads and searches, writes, edits and patches, shell commands, delegations —
 * joins one tools run, so mixed sequences collapse into a single summary. Low wraps every
 * run of tools and thoughts in one activity summary. Hidden reasoning nests inside the run
 * it separates: a settled thought renders no row, so it must not end the run. Shown
 * reasoning keeps a sibling row and does end it. Questions and tools without a summary
 * stand alone.
 */
export function partPath(
  part: AppendPart,
  verbosity: Verbosity,
  reasoning: Reasoning = defaultReasoning,
): readonly GroupKind[] {
  const name = part.type === "tool" ? canonicalToolName(part.name.toLowerCase()) : ""
  if (name === "question") return []
  const activity: GroupKind[] = verbosity === "low" && part.type !== "text" ? ["activity"] : []
  if (part.type === "reasoning")
    return verbosity !== "low" && reasoning === "hidden"
      ? [...activity, "tools", "reasoning"]
      : [...activity, "reasoning"]
  if (part.type === "tool" && toolCategory(name)) return [...activity, "tools"]
  return activity
}

/** Instruction loads group; other messages stand alone. */
export function messagePath(message: SessionMessageInfo, verbosity: Verbosity): readonly GroupKind[] {
  if (instructionPaths(message).length === 0) return []
  return verbosity === "low" ? ["activity", "instructions"] : ["instructions"]
}

/** Files loaded by an instruction message; one load can carry several. */
export function instructionPaths(message: SessionMessageInfo | undefined): string[] {
  if (message?.type !== "synthetic") return []
  const instruction = message.metadata?.instruction
  if (typeof instruction !== "object" || instruction === null || Array.isArray(instruction)) return []
  return Array.isArray(instruction.paths)
    ? instruction.paths.filter((path): path is string => typeof path === "string")
    : []
}

/** Production rules only: keep lifecycle/status decisions outside the tree engine. */
export function append(
  rows: SessionRow[],
  ref: PartRef,
  part: AppendPart,
  index = rows.length,
  verbosity = defaultVerbosity,
  reasoning: Reasoning = defaultReasoning,
) {
  const [node] = groupEntries<SessionEntry, GroupKind>([{ type: "part", ref }], () =>
    partPath(part, verbosity, reasoning),
  )
  if (node.type === "entry") {
    completePrevious(rows, index)
    rows.splice(index, 0, node.entry)
    return
  }
  // A footer trails the run it follows. A part that continues that run joins the group
  // before it, so the run stays one row and the footer renders after it.
  const start = footerStart(rows, index)
  const previous = rows[start - 1]
  if (previous?.type === "group" && previous.kind === node.kind) {
    // Permission-blocked tools remain at the end, just as the former refs/pending
    // partition did. Inserting a new ref must precede those blocked tools.
    const pending = previous.kind === "tools" ? previous.pending.length : 0
    const [left, right] = splitGroups([previous], previous.size - pending)
    const [merged] = mergeGroups(mergeGroups(left, [node]), right)
    if (merged.type !== "group") throw new Error("Expected merged session group")
    previous.children = merged.children
    previous.size = merged.size
    // A part that joins a settled run reopens it: the trailing footer that used to be the marker
    // is gone for a clean finish, so the completed flag itself is the marker.
    if (start < index || previous.completed) previous.completed = false
    return
  }
  completePrevious(rows, index)
  rows.splice(
    index,
    0,
    sessionGroup(node, node.kind === "reasoning" && part.type === "reasoning" && part.time?.completed !== undefined),
  )
}

/** First index of the footer rows trailing `index`, so a continuing part joins the run they follow. */
function footerStart(rows: readonly SessionRow[], index: number) {
  let at = index
  while (at > 0 && rows[at - 1]?.type === "assistant-footer") at--
  return at
}

export function completePrevious(rows: SessionRow[], index = rows.length) {
  const previous = rows[index - 1]
  if (previous?.type === "group") previous.completed = true
}

/** Part references for an existing production subgroup, not a flat timeline. */
export function groupRefs(row: SessionGroup, includePending = false): PartRef[] {
  const pending = !includePending && carriesPending(row) ? row.pending : []
  const visit = (nodes: readonly GroupNode<SessionEntry, GroupKind>[]): PartRef[] =>
    nodes.flatMap((node) => {
      if (node.type === "group") return visit(node.children)
      if (node.entry.type !== "part") return []
      const ref = node.entry.ref
      if (pending.some((item) => item.messageID === ref.messageID && item.partID === ref.partID)) return []
      return [ref]
    })
  return visit(row.children)
}

export function partitionPending(rows: SessionRow[], pending: Set<string>) {
  rows.forEach((row) => {
    if (row.type !== "group" || !carriesPending(row)) return
    // The production tools rule creates direct part children. Preserve the existing
    // stable partition order when permissions are admitted or dismissed. Activity
    // groups render blocked tools outside the summary without reordering.
    if (row.kind === "tools") {
      const blocked = (node: GroupNode<SessionEntry, GroupKind>) =>
        node.type === "entry" && node.entry.type === "part" && pending.has(node.entry.ref.partID)
      row.children = [...row.children.filter((node) => !blocked(node)), ...row.children.filter(blocked)]
    }
    row.pending = groupRefs(row, true).filter((ref) => pending.has(ref.partID))
  })
}

export function hasPart(rows: SessionRow[], ref: PartRef) {
  return rows.some((row) => {
    if (row.type === "part") return row.ref.messageID === ref.messageID && row.ref.partID === ref.partID
    if (row.type !== "group") return false
    return groupRefs(row, true).some((item) => item.messageID === ref.messageID && item.partID === ref.partID)
  })
}
