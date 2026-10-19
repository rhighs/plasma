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

const DRAFT_KEY = "supercode:self-inspect:draft"

type Props = {
  build: Build
  onInvestigate: (text: string) => void
}

export function SelfInspect({ build, onInvestigate }: Props) {
  const [on, setOn] = useState(false)
  const [sels, setSels] = useState<Selection[]>([])
  const [hover, setHover] = useState<Element | null>(null)
  const [comment, setComment] = useState(() => loadDraft(localStorage, DRAFT_KEY))
  const [, setTick] = useState(0)
  const first = useRef(true)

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
        <p className="text-xs text-content/60">
          Reporting to Endurance is not available yet. Your comment stays on this device.
        </p>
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
