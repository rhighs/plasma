import { useEffect, useRef, useState } from "react"
import { createPortal } from "react-dom"
import { LAYER } from "../../../shared/lib/layers"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { MarkdownPreview } from "./AgentMarkdown"

type Props = {
  cwd: string
  transport: Pick<SupercodeTransport, "wikiList" | "wikiRead">
  onClose: () => void
}

type Page = { path: string; size: number; modified: number }

export function WikiDialog({ cwd, transport, onClose }: Props) {
  const [pages, setPages] = useState<Page[]>()
  const [open, setOpen] = useState<string>()
  const [text, setText] = useState<string>()
  const [err, setErr] = useState<string>()
  const closeRef = useRef<HTMLButtonElement>(null)

  useEffect(() => {
    closeRef.current?.focus()
  }, [])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return
      event.preventDefault()
      event.stopPropagation()
      onClose()
    }
    window.addEventListener("keydown", onKey, true)
    return () => window.removeEventListener("keydown", onKey, true)
  }, [onClose])

  useEffect(() => {
    let live = true
    transport.wikiList(cwd).then(
      (idx) => live && setPages([...idx.pages]),
      (e: unknown) => live && setErr(e instanceof Error ? e.message : String(e)),
    )
    return () => {
      live = false
    }
  }, [cwd, transport])

  useEffect(() => {
    if (!open) return
    let live = true
    setText(undefined)
    transport.wikiRead(cwd, open).then(
      (res) => live && setText(res.content),
      (e: unknown) => live && setErr(e instanceof Error ? e.message : String(e)),
    )
    return () => {
      live = false
    }
  }, [cwd, open, transport])

  return createPortal(
    <div className="fixed inset-0" style={{ zIndex: LAYER.dialog }}>
      <div className="absolute inset-0 z-0 bg-black/30" onMouseDown={onClose} />
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Project wiki"
        onMouseDown={(event) => event.stopPropagation()}
        className="absolute z-[1] left-1/2 top-[8%] flex h-[80vh] w-[min(920px,calc(100vw-24px))] -translate-x-1/2 flex-col gap-3 rounded-lg border border-content/10 bg-background-base p-4 shadow-xl backdrop-blur-xl dark:bg-content/5"
      >
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-[13px] font-medium leading-tight text-content">Project wiki</h2>
          <button
            ref={closeRef}
            type="button"
            onClick={onClose}
            className="rounded-md bg-content/10 px-2 py-1 text-[12px] text-content hover:bg-content/15"
          >
            Close
          </button>
        </div>
        {err ? (
          <p role="alert" className="text-[12px] text-content/70">
            {err}
          </p>
        ) : null}
        <div className="flex min-h-0 flex-1 gap-3">
          <nav aria-label="Wiki pages" className="flex w-56 shrink-0 flex-col gap-0.5 overflow-y-auto">
            {pages === undefined ? <p className="text-[12px] text-content/55">Loading…</p> : null}
            {pages?.length === 0 ? (
              <p className="text-[12px] text-content/55">No wiki pages generated for this project yet.</p>
            ) : null}
            {pages?.map((page) => (
              <button
                key={page.path}
                type="button"
                aria-current={open === page.path}
                onClick={() => setOpen(page.path)}
                className={`truncate rounded-md px-2 py-1 text-left text-[12px] hover:bg-content/10 ${
                  open === page.path ? "bg-content/10 text-content" : "text-content/70"
                }`}
              >
                {page.path}
              </button>
            ))}
          </nav>
          <div className="min-w-0 flex-1 overflow-hidden rounded-md border border-content/10">
            {text !== undefined ? <MarkdownPreview text={text} cwd={cwd} /> : null}
            {text === undefined && open ? <p className="p-3 text-[12px] text-content/55">Loading…</p> : null}
            {!open ? <p className="p-3 text-[12px] text-content/55">Select a page.</p> : null}
          </div>
        </div>
      </div>
    </div>,
    document.body,
  )
}
