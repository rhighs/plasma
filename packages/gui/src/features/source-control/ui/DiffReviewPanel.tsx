import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { AlertCircle, Check, Loader, MessageSquarePlus, Search, Square, X } from "../../../shared/ui/icons"
import { formatEditorSelectionReference } from "../../files/model/editorSelection"
import type { SelectionAnchor } from "../../files/model/selectionContext"
import { requestAddToChat } from "../../sessions/model/quoteDraft"
import {
  buildReviewSnapshot,
  isFindingStale,
  startReview,
  type MergedFinding,
  type ReviewHandle,
  type ReviewRunState,
  type ReviewSource,
  type ReviewerSpec,
  type RunReviewer,
} from "../model/diffReview"

export type DiffReviewConfig = {
  choices: ReviewerSpec[]
  run: RunReviewer
}

export type ReviewFocus = { anchor: SelectionAnchor; comment: string }

export function useDiffReview(files: readonly ReviewSource[], cfg?: DiffReviewConfig) {
  const [open, setOpen] = useState(false)
  const [state, setState] = useState<ReviewRunState | null>(null)
  const [picked, setPicked] = useState<string[] | null>(null)
  const handle = useRef<ReviewHandle | null>(null)
  const seq = useRef(0)
  const filesRef = useRef(files)
  filesRef.current = files
  const cfgRef = useRef(cfg)
  cfgRef.current = cfg

  const selected = useMemo(() => {
    const ids = picked ?? cfg?.choices.slice(0, 1).map((c) => c.id) ?? []
    return ids.filter((id) => cfg?.choices.some((c) => c.id === id))
  }, [cfg, picked])
  const selectedRef = useRef(selected)
  selectedRef.current = selected

  const start = useCallback((focus?: ReviewFocus) => {
    const c = cfgRef.current
    if (!c) return
    const specs = c.choices.filter((x) => selectedRef.current.includes(x.id))
    if (specs.length === 0) return
    const snapshot = buildReviewSnapshot(filesRef.current)
    handle.current?.cancel()
    const id = ++seq.current
    setOpen(true)
    handle.current = startReview({
      snapshot,
      specs,
      focus,
      run: c.run,
      onChange: (s) => {
        if (id === seq.current) setState(s)
      },
    })
  }, [])

  const cancel = useCallback(() => handle.current?.cancel(), [])

  const toggle = useCallback((id: string) => {
    setPicked((prev) => {
      const cur = prev ?? selectedRef.current
      return cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]
    })
  }, [])

  useEffect(
    () => () => {
      seq.current += 1
      handle.current?.cancel()
    },
    [],
  )

  return { open, setOpen, state, selected, toggle, start, cancel }
}

export type DiffReview = ReturnType<typeof useDiffReview>

export function DiffReviewButton({ review }: { review: DiffReview }) {
  const running = review.state?.phase === "running"
  return (
    <button
      type="button"
      title="Review changes"
      aria-label="Review changes"
      aria-expanded={review.open}
      onClick={() => review.setOpen(!review.open)}
      className="flex h-7 items-center gap-1 rounded-md px-1.5 text-[12px] text-content/55 hover:bg-content/10 hover:text-content"
    >
      {running ? (
        <Loader className="size-3.5 animate-spin" strokeWidth={1.75} />
      ) : (
        <Search className="size-3.5" strokeWidth={1.75} />
      )}
      Review
    </button>
  )
}

export function DiffReviewPanel({
  review,
  choices,
  files,
}: {
  review: DiffReview
  choices: ReviewerSpec[]
  files: readonly ReviewSource[]
}) {
  const state = review.state
  const running = state?.phase === "running"
  const current = useMemo(() => buildReviewSnapshot(files).lines, [files])
  if (!review.open) return null
  return (
    <div
      role="region"
      aria-label="Diff review"
      className="max-h-72 shrink-0 overflow-y-auto border-b border-stroke px-3 py-2 text-[12px]"
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {choices.map((c) => (
          <label key={c.id} className="flex items-center gap-1.5 text-content/70">
            <input
              type="checkbox"
              checked={review.selected.includes(c.id)}
              disabled={running}
              onChange={() => review.toggle(c.id)}
            />
            {c.label}
          </label>
        ))}
        <span className="ml-auto flex items-center gap-1">
          {running ? (
            <button
              type="button"
              onClick={review.cancel}
              className="flex h-6 items-center gap-1 rounded-md px-2 text-content/70 hover:bg-content/10"
            >
              <Square className="size-3" strokeWidth={1.75} />
              Cancel review
            </button>
          ) : (
            <button
              type="button"
              disabled={review.selected.length === 0}
              onClick={() => review.start()}
              className="flex h-6 items-center rounded-md bg-content px-2 text-background-base hover:opacity-80 disabled:opacity-40"
            >
              {state ? "Review again" : "Start review"}
            </button>
          )}
          <button
            type="button"
            title="Close review"
            aria-label="Close review"
            onClick={() => review.setOpen(false)}
            className="grid size-6 place-items-center rounded-md text-content/45 hover:bg-content/10"
          >
            <X className="size-3" strokeWidth={1.75} />
          </button>
        </span>
      </div>
      {state ? (
        <>
          <p className="mt-2 text-content/45">
            Snapshot {state.snapshot.hash} · {state.snapshot.paths.length}{" "}
            {state.snapshot.paths.length === 1 ? "file" : "files"}
            {state.snapshot.omitted.length > 0 ? ` · ${state.snapshot.omitted.length} omitted for size` : ""}
          </p>
          <ul className="mt-1 flex flex-col gap-0.5">
            {state.reviewers.map((r) => (
              <li key={r.spec.id} data-reviewer={r.spec.id} data-status={r.status} className="flex items-center gap-2">
                <span className="text-content/80">{r.spec.label}</span>
                <span className="text-content/45">
                  {r.status === "running"
                    ? `Reviewing · ${r.events} ${r.events === 1 ? "step" : "steps"}`
                    : r.status === "done"
                      ? `Done · ${r.findings.length} ${r.findings.length === 1 ? "finding" : "findings"}`
                      : r.status === "cancelled"
                        ? "Cancelled"
                        : (r.error ?? "Failed")}
                </span>
              </li>
            ))}
          </ul>
          {state.phase !== "running" ? (
            state.merged.length === 0 ? (
              <p className="mt-2 flex items-center gap-1.5 text-content/55">
                <Check className="size-3" strokeWidth={2} />
                {state.phase === "cancelled" ? "No findings before cancellation" : "No findings"}
              </p>
            ) : (
              <ul className="mt-2 flex flex-col gap-1.5">
                {state.merged.map((f) => (
                  <FindingRow
                    key={f.id}
                    finding={f}
                    count={state.reviewers.length}
                    stale={isFindingStale(state.snapshot, f, (k) => current.get(k))}
                  />
                ))}
              </ul>
            )
          ) : null}
        </>
      ) : null}
    </div>
  )
}

function FindingRow({ finding, count, stale }: { finding: MergedFinding; count: number; stale: boolean }) {
  const ref = formatEditorSelectionReference(finding)
  return (
    <li
      data-finding={finding.id}
      data-stale={stale}
      className={`rounded-md border border-content/10 p-2 ${stale ? "opacity-60" : ""}`}
    >
      <div className="flex items-center gap-2">
        <span className="font-semibold text-content/80 uppercase">{finding.severity}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-content/55">{ref}</span>
        {stale ? (
          <span role="status" className="flex items-center gap-1 text-content/70">
            <AlertCircle className="size-3" strokeWidth={1.75} />
            Stale
          </span>
        ) : null}
        <button
          type="button"
          title="Add finding to chat"
          aria-label="Add finding to chat"
          onClick={() =>
            requestAddToChat(
              [
                `${ref} [${finding.severity}] ${finding.title}`,
                ...finding.votes.map((v) => v.detail).filter(Boolean),
              ].join("\n\n"),
              "plain",
            )
          }
          className="grid size-6 place-items-center rounded-md text-content/45 hover:bg-content/10"
        >
          <MessageSquarePlus className="size-3.5" strokeWidth={1.75} />
        </button>
      </div>
      <p className="mt-1 text-content/85">{finding.title}</p>
      {finding.disputed ? <p className="mt-1 text-content/70">Reviewers disagree on severity</p> : null}
      {count > 1 ? (
        <p className="mt-1 text-content/45">
          Flagged by {finding.votes.length} of {count} reviewers
        </p>
      ) : null}
      {finding.votes.map((v) => (
        <p key={v.reviewer} className="mt-1 text-content/55">
          <span className="text-content/75">
            {v.reviewer} ({v.severity}):
          </span>{" "}
          {v.detail || v.title}
        </p>
      ))}
    </li>
  )
}
