import { formatSelectionContext, type SelectionAnchor, type SelectionSide } from "../../files/model/selectionContext"
import type { HarnessId } from "../../sessions/model/harnessIds"
import type { UnifiedBlock } from "./unifiedDiff"

export const REVIEW_MAX_CHARS = 200_000

export type ReviewSeverity = "high" | "medium" | "low" | "info"

const SEVERITY_RANK: Record<ReviewSeverity, number> = { high: 3, medium: 2, low: 1, info: 0 }

export type ReviewSource = { path: string; blocks: readonly UnifiedBlock[] }

export type ReviewSnapshot = {
  hash: string
  text: string
  paths: string[]
  omitted: string[]
  lines: Map<string, string>
}

export type ReviewFinding = {
  path: string
  side: SelectionSide
  startLine: number
  endLine: number
  severity: ReviewSeverity
  title: string
  detail: string
}

export type ReviewVote = {
  reviewer: string
  severity: ReviewSeverity
  title: string
  detail: string
}

export type MergedFinding = {
  id: string
  path: string
  side: SelectionSide
  startLine: number
  endLine: number
  severity: ReviewSeverity
  title: string
  votes: ReviewVote[]
  disputed: boolean
}

export type ReviewerSpec = { id: string; label: string; harness: HarnessId; model?: string }

export type ReviewerStatus = "running" | "done" | "failed" | "cancelled"

export type ReviewerState = {
  spec: ReviewerSpec
  status: ReviewerStatus
  events: number
  error?: string
  findings: ReviewFinding[]
}

export type ReviewPhase = "running" | "done" | "cancelled"

export type ReviewRunState = {
  snapshot: ReviewSnapshot
  phase: ReviewPhase
  reviewers: ReviewerState[]
  merged: MergedFinding[]
}

export type RunReviewer = (req: {
  spec: ReviewerSpec
  prompt: string
  signal: AbortSignal
  onEvent: () => void
}) => Promise<string>

export function lineKey(path: string, side: SelectionSide, num: number): string {
  return `${path}\0${side}:${num}`
}

export function buildReviewSnapshot(files: readonly ReviewSource[]): ReviewSnapshot {
  const lines = new Map<string, string>()
  const parts: string[] = []
  const paths: string[] = []
  const omitted: string[] = []
  let size = 0
  for (const file of files) {
    const body: string[] = []
    for (const block of file.blocks) {
      for (const line of block.lines) {
        if (line.kind === "hunk") {
          if (block.kind === "hunk") body.push(line.text)
          continue
        }
        if (line.kind !== "add" && line.oldNumber != null)
          lines.set(lineKey(file.path, "old", line.oldNumber), line.text)
        if (line.kind !== "del" && line.newNumber != null)
          lines.set(lineKey(file.path, "new", line.newNumber), line.text)
        if (block.kind === "fold") continue
        if (line.kind === "del") body.push(`-${line.oldNumber}: ${line.text}`)
        else body.push(`${line.kind === "add" ? "+" : " "}${line.newNumber}: ${line.text}`)
      }
    }
    if (body.length === 0) continue
    const text = `### ${file.path}\n${body.join("\n")}`
    if (size + text.length > REVIEW_MAX_CHARS) {
      omitted.push(file.path)
      continue
    }
    size += text.length
    parts.push(text)
    paths.push(file.path)
  }
  const text = parts.join("\n\n")
  return { hash: hashText(text), text, paths, omitted, lines }
}

function hashText(text: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i)
    h = Math.imul(h, 0x01000193)
  }
  return (h >>> 0).toString(16).padStart(8, "0")
}

export function buildReviewPrompt(
  snapshot: ReviewSnapshot,
  focus?: { anchor: SelectionAnchor; comment: string },
): string {
  const sections = [
    "You are an independent, read-only code reviewer. Do not modify files, run mutating commands, or ask questions. You may read files in the working directory for context, but the diff below is the pinned snapshot you are reviewing; the working tree may have changed since.",
    "Report real defects only: bugs, regressions, missing handling, unsafe behaviour, missing tests for changed behaviour. Skip style nitpicks. If you find nothing, return an empty array.",
    'Reply with one JSON array in a ```json fence and nothing else. Each item: {"path": string, "side": "new" | "old", "startLine": number, "endLine": number, "severity": "high" | "medium" | "low" | "info", "title": string, "detail": string}. Line numbers are the numbers shown in the snapshot ("new" for lines marked + or a space, "old" for lines marked -).',
  ]
  if (focus) {
    sections.push(
      `Pay particular attention to this selection and the reviewer's comment on it:\n\n${formatSelectionContext(focus.anchor, focus.comment)}`,
    )
  }
  if (snapshot.omitted.length > 0) {
    sections.push(`Files omitted from the snapshot for size:\n${snapshot.omitted.map((p) => `- ${p}`).join("\n")}`)
  }
  sections.push(`## Snapshot ${snapshot.hash}\n\n${snapshot.text}`)
  return sections.join("\n\n")
}

export function parseFindings(output: string): ReviewFinding[] | null {
  const fenced = /```(?:json)?\s*([\s\S]*?)```/.exec(output)
  const src = (fenced?.[1] ?? output).trim()
  const val = parseJson(src) ?? parseJson(src.slice(src.indexOf("["), src.lastIndexOf("]") + 1))
  if (!Array.isArray(val)) return null
  return val.flatMap((item): ReviewFinding[] => {
    if (typeof item !== "object" || item === null) return []
    const r = item as Record<string, unknown>
    const start = Number(r.startLine)
    const end = r.endLine == null ? start : Number(r.endLine)
    if (typeof r.path !== "string" || !r.path || typeof r.title !== "string" || !r.title.trim()) return []
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 1) return []
    const severity: ReviewSeverity =
      typeof r.severity === "string" && r.severity in SEVERITY_RANK ? (r.severity as ReviewSeverity) : "info"
    return [
      {
        path: r.path,
        side: r.side === "old" ? "old" : "new",
        startLine: Math.min(start, end),
        endLine: Math.max(start, end),
        severity,
        title: r.title.trim(),
        detail: typeof r.detail === "string" ? r.detail.trim() : "",
      },
    ]
  })
}

function parseJson(src: string): unknown {
  if (!src) return null
  try {
    return JSON.parse(src)
  } catch {
    return null
  }
}

export function mergeFindings(reviewers: readonly ReviewerState[]): MergedFinding[] {
  const merged: MergedFinding[] = []
  for (const reviewer of reviewers) {
    const claimed = new Set<MergedFinding>()
    for (const f of reviewer.findings) {
      const hit = merged.find((m) => !claimed.has(m) && sameIssue(m, f))
      const vote: ReviewVote = {
        reviewer: reviewer.spec.id,
        severity: f.severity,
        title: f.title,
        detail: f.detail,
      }
      if (!hit) {
        const entry: MergedFinding = {
          id: `${f.path}:${f.side}:${f.startLine}-${f.endLine}:${merged.length}`,
          path: f.path,
          side: f.side,
          startLine: f.startLine,
          endLine: f.endLine,
          severity: f.severity,
          title: f.title,
          votes: [vote],
          disputed: false,
        }
        merged.push(entry)
        claimed.add(entry)
        continue
      }
      claimed.add(hit)
      hit.votes.push(vote)
      hit.startLine = Math.min(hit.startLine, f.startLine)
      hit.endLine = Math.max(hit.endLine, f.endLine)
      if (SEVERITY_RANK[f.severity] > SEVERITY_RANK[hit.severity]) hit.severity = f.severity
      hit.disputed = new Set(hit.votes.map((v) => v.severity)).size > 1
    }
  }
  return merged.sort(
    (a, b) =>
      SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] ||
      a.path.localeCompare(b.path) ||
      a.startLine - b.startLine,
  )
}

function sameIssue(m: MergedFinding, f: ReviewFinding): boolean {
  if (m.path !== f.path || m.side !== f.side) return false
  if (f.startLine > m.endLine || f.endLine < m.startLine) return false
  return titleSimilarity(m.title, f.title) >= 0.4
}

function titleSimilarity(a: string, b: string): number {
  const ta = tokens(a)
  const tb = tokens(b)
  if (ta.size === 0 || tb.size === 0) return 0
  let shared = 0
  for (const t of ta) if (tb.has(t)) shared++
  return shared / (ta.size + tb.size - shared)
}

function tokens(text: string): Set<string> {
  return new Set(
    text
      .toLowerCase()
      .split(/[^a-z0-9]+/)
      .filter((t) => t.length > 2),
  )
}

export function isFindingStale(
  snapshot: ReviewSnapshot,
  finding: Pick<MergedFinding, "path" | "side" | "startLine" | "endLine">,
  current: (key: string) => string | undefined,
): boolean {
  for (let n = finding.startLine; n <= finding.endLine; n++) {
    const key = lineKey(finding.path, finding.side, n)
    const was = snapshot.lines.get(key)
    if (was !== undefined && current(key) !== was) return true
  }
  return false
}

export type ReviewHandle = { cancel: () => void; done: Promise<ReviewRunState> }

export function startReview(opts: {
  snapshot: ReviewSnapshot
  specs: readonly ReviewerSpec[]
  focus?: { anchor: SelectionAnchor; comment: string }
  run: RunReviewer
  onChange: (state: ReviewRunState) => void
}): ReviewHandle {
  const ctl = new AbortController()
  const prompt = buildReviewPrompt(opts.snapshot, opts.focus)
  const state: ReviewRunState = {
    snapshot: opts.snapshot,
    phase: "running",
    reviewers: opts.specs.map((spec) => ({ spec, status: "running", events: 0, findings: [] })),
    merged: [],
  }
  const emit = () =>
    opts.onChange({ ...state, reviewers: state.reviewers.map((r) => ({ ...r })), merged: state.merged })

  const settle = (r: ReviewerState, patch: Partial<ReviewerState>) => {
    if (r.status !== "running") return
    Object.assign(r, patch)
    if (state.reviewers.every((x) => x.status !== "running")) {
      state.merged = mergeFindings(state.reviewers)
      state.phase = "done"
    }
    emit()
  }

  const jobs = state.reviewers.map((r) =>
    opts
      .run({
        spec: r.spec,
        prompt,
        signal: ctl.signal,
        onEvent: () => {
          if (r.status !== "running" || ctl.signal.aborted) return
          r.events += 1
          emit()
        },
      })
      .then(
        (out) => {
          if (ctl.signal.aborted) return
          const findings = parseFindings(out)
          if (!findings) return settle(r, { status: "failed", error: "Reviewer did not return a findings list" })
          settle(r, { status: "done", findings })
        },
        (err: unknown) => {
          if (ctl.signal.aborted) return
          settle(r, { status: "failed", error: err instanceof Error ? err.message : "Reviewer failed" })
        },
      ),
  )

  emit()
  return {
    cancel: () => {
      if (ctl.signal.aborted || state.phase !== "running") return
      ctl.abort()
      for (const r of state.reviewers) if (r.status === "running") r.status = "cancelled"
      state.merged = mergeFindings(state.reviewers)
      state.phase = "cancelled"
      emit()
    },
    done: Promise.all(jobs).then(() => ({ ...state })),
  }
}
