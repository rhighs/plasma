import { useEffect, useRef, useState } from "react"
import {
  bundle,
  INSPECT_EVENT,
  loadDraft,
  prompt,
  refresh,
  saveDraft,
  status,
  toggle,
  type Build,
  type Selection,
} from "../model/inspect"
import { startPicker } from "../model/picker"
import { loadReport, newDraft, ready, request, saveReport, type ReportDraft, type ReportRequest } from "../model/report"

const DRAFT_KEY = "supercode:self-inspect:draft"
const REPORT_KEY = "supercode:self-inspect:report"

type Phase = { at: "idle" } | { at: "sending" } | { at: "done"; ref: string } | { at: "failed"; msg: string }

type Props = {
  build: Build
  onInvestigate: (text: string) => void
  listServers: () => Promise<string[]>
  onReport: (req: ReportRequest) => Promise<{ ref: string; title: string }>
}

export function SelfInspect({ build, onInvestigate, listServers, onReport }: Props) {
  const [on, setOn] = useState(false)
  const [sels, setSels] = useState<Selection[]>([])
  const [hover, setHover] = useState<Element | null>(null)
  const [comment, setComment] = useState(() => loadDraft(localStorage, DRAFT_KEY))
  const [, setTick] = useState(0)
  const first = useRef(true)
  const [draft, setDraft] = useState<ReportDraft | null>(() => loadReport(localStorage, REPORT_KEY))
  const [open, setOpen] = useState(false)
  const [servers, setServers] = useState<string[]>([])
  const [phase, setPhase] = useState<Phase>({ at: "idle" })

  useEffect(() => {
    const onToggle = () => setOn((v) => !v)
    const onKey = (e: KeyboardEvent) => {
      if (e.code !== "KeyB" || !e.altKey || !(e.metaKey || e.ctrlKey) || e.shiftKey) return
      e.preventDefault()
      setOn((v) => !v)
    }
    window.addEventListener(INSPECT_EVENT, onToggle)
    window.addEventListener("keydown", onKey)
    return () => {
      window.removeEventListener(INSPECT_EVENT, onToggle)
      window.removeEventListener("keydown", onKey)
    }
  }, [])

  useEffect(() => {
    if (!on) return
    return startPicker(document, {
      onHover: setHover,
      onPick: (el) => setSels((cur) => toggle(cur, el, Date.now())),
      onExit: () => setOn(false),
    })
  }, [on])

  useEffect(() => {
    if (!on) {
      setHover(null)
      return
    }
    const id = window.setInterval(() => setTick((n) => n + 1), 250)
    return () => window.clearInterval(id)
  }, [on])

  useEffect(() => {
    if (first.current) {
      first.current = false
      return
    }
    saveDraft(localStorage, DRAFT_KEY, comment)
  }, [comment])

  useEffect(() => {
    saveReport(localStorage, REPORT_KEY, draft)
  }, [draft])

  useEffect(() => {
    if (!on || !open) return
    void listServers().then(setServers, () => setServers([]))
  }, [on, open, listServers])

  if (!on) return null

  const view = sels.map((s) => ({ s, st: status(s) }))
  const live = sels.filter((s) => s.el.isConnected)
  const data = bundle(sels, comment, build, location.pathname, Date.now())
  const investigate = () => {
    onInvestigate(prompt(data))
    saveDraft(localStorage, DRAFT_KEY, "")
    setComment("")
    setSels([])
    setOn(false)
  }

  const req = draft ? request(draft, data) : null
  const file = () => {
    if (!req || !draft) return
    setPhase({ at: "sending" })
    onReport(req).then(
      (res) => {
        setPhase({ at: "done", ref: res.ref })
        setDraft(null)
        setOpen(false)
      },
      (err: unknown) =>
        setPhase({ at: "failed", msg: err instanceof Error ? err.message : "Endurance could not be reached" }),
    )
  }
  const edit = (patch: Partial<ReportDraft>) => setDraft((cur) => ({ ...(cur ?? newDraft()), ...patch }))

  return (
    <div data-inspect-ui className="pointer-events-none fixed inset-0 z-[2000]">
      {hover && !sels.some((s) => s.el === hover) ? <Box el={hover} cls="border-dashed border-content/60" /> : null}
      {view.map(({ s, st }) => (
        <Box key={s.snap.key + s.at} el={s.el} cls={st === "stale" ? "hidden" : "border-content bg-content/10"} />
      ))}
      <aside
        data-inspect-ui
        role="complementary"
        aria-label="Inspect and report"
        className="pointer-events-auto absolute right-3 bottom-3 flex max-h-[70vh] w-80 flex-col gap-2 overflow-y-auto rounded-lg border border-content/7 bg-background-base p-3 text-sm shadow-lg"
      >
        <div className="flex items-center justify-between">
          <span className="font-semibold">Inspect and report</span>
          <button type="button" className="text-content/60" onClick={() => setOn(false)}>
            Exit
          </button>
        </div>
        <p className="text-xs text-content/60">
          Click or focus and press Enter to select without activating. Escape exits.
        </p>
        <ul className="flex flex-col gap-1" aria-label="Selected elements">
          {view.map(({ s, st }) => (
            <li key={s.snap.key + s.at} className="flex items-center justify-between gap-2 text-xs">
              <span className="truncate">{s.snap.label ?? s.snap.text ?? s.snap.key}</span>
              <span data-status={st} className="shrink-0 text-content/60">
                {st === "live" ? "live" : st === "changed" ? "changed since snapshot" : "no longer on screen"}
              </span>
              <button
                type="button"
                className="shrink-0 text-content/60"
                onClick={() => setSels((cur) => cur.filter((c) => c !== s))}
              >
                {st === "stale" ? "Reselect" : "Remove"}
              </button>
            </li>
          ))}
        </ul>
        <textarea
          aria-label="What went wrong"
          className="min-h-16 rounded border border-content/7 bg-transparent p-2"
          placeholder="What did you expect, and what happened?"
          value={comment}
          onChange={(e) => setComment(e.target.value)}
        />
        <details>
          <summary className="cursor-pointer text-xs text-content/60">Preview shared context (redacted)</summary>
          <pre className="mt-1 max-h-40 overflow-auto text-[10px]">{JSON.stringify(data, null, 2)}</pre>
        </details>
        <div className="flex gap-2">
          <button
            type="button"
            className="rounded bg-content/8 px-2 py-1 disabled:opacity-40"
            disabled={live.length === 0}
            onClick={investigate}
          >
            Investigate together
          </button>
          <button
            type="button"
            className="rounded px-2 py-1 text-content/60"
            disabled={sels.length === 0}
            onClick={() => setSels((cur) => refresh(cur, Date.now()))}
          >
            Refresh snapshot
          </button>
        </div>
        <button
          type="button"
          className="self-start rounded px-2 py-1 text-content/60"
          onClick={() => {
            setDraft((cur) => cur ?? newDraft())
            setOpen((v) => !v)
          }}
        >
          {open ? "Hide report" : "Report to Endurance"}
        </button>
        {phase.at === "done" ? (
          <p role="status" className="text-xs">
            Filed and verified as {phase.ref}.
          </p>
        ) : null}
        {open && draft && req ? (
          <section aria-label="Report to Endurance" className="flex flex-col gap-2">
            <input
              aria-label="Report title"
              className="rounded border border-content/7 bg-transparent p-1"
              placeholder="Title"
              value={draft.title}
              onChange={(e) => edit({ title: e.target.value })}
            />
            <textarea
              aria-label="Expected behavior"
              className="min-h-10 rounded border border-content/7 bg-transparent p-1"
              placeholder="Expected"
              value={draft.expected}
              onChange={(e) => edit({ expected: e.target.value })}
            />
            <textarea
              aria-label="Actual behavior"
              className="min-h-10 rounded border border-content/7 bg-transparent p-1"
              placeholder="Actual"
              value={draft.actual}
              onChange={(e) => edit({ actual: e.target.value })}
            />
            <textarea
              aria-label="Steps to reproduce"
              className="min-h-10 rounded border border-content/7 bg-transparent p-1"
              placeholder="Steps to reproduce"
              value={draft.steps}
              onChange={(e) => edit({ steps: e.target.value })}
            />
            <select
              aria-label="Endurance server"
              className="rounded border border-content/7 bg-transparent p-1"
              value={draft.server}
              onChange={(e) => edit({ server: e.target.value })}
            >
              <option value="">Choose a connected MCP server</option>
              {servers.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
            <input
              aria-label="Board"
              className="rounded border border-content/7 bg-transparent p-1"
              placeholder="Board"
              value={draft.board}
              onChange={(e) => edit({ board: e.target.value })}
            />
            <p className="text-xs text-content/60">Exactly this redacted payload is sent when you confirm.</p>
            <pre aria-label="Report preview" className="max-h-40 overflow-auto text-[10px]">
              {JSON.stringify({ ...req, confirm: undefined }, null, 2)}
            </pre>
            {phase.at === "failed" ? (
              <p role="alert" className="text-xs">
                Not submitted: {phase.msg}. Your draft is kept; confirming again will not create a duplicate.
              </p>
            ) : null}
            <button
              type="button"
              className="self-start rounded bg-content/8 px-2 py-1 disabled:opacity-40"
              disabled={!ready(draft, live.length > 0) || phase.at === "sending"}
              onClick={file}
            >
              {phase.at === "sending" ? "Filing" : "Confirm and file"}
            </button>
          </section>
        ) : null}
      </aside>
    </div>
  )
}

function Box({ el, cls }: { el: Element; cls: string }) {
  const r = el.getBoundingClientRect()
  return (
    <div
      className={`absolute rounded border-2 ${cls}`}
      style={{ left: r.left, top: r.top, width: r.width, height: r.height }}
    />
  )
}
