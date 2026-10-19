import type { SessionNativeImportPreview } from "@supercode/client"
import { useEffect, useRef, useState } from "react"
import { createPortal } from "react-dom"
import { LAYER } from "../../../shared/lib/layers"
import {
  nativeCapabilityLines,
  nativeSourceLabel,
  previewNativeFile,
  type NativeHistoryApi,
} from "../model/nativeHistory"

type Entry = {
  key: string
  name: string
  content: string
  preview?: SessionNativeImportPreview
  error?: string
  importing?: boolean
}

type Props = {
  api: NativeHistoryApi
  cwd: string
  onClose: () => void
  onImported: (imported: Awaited<ReturnType<NativeHistoryApi["import"]>>) => void
}

export function NativeHistoryDialog({ api, cwd, onClose, onImported }: Props) {
  const [entries, setEntries] = useState<Entry[]>([])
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

  const patch = (key: string, update: Partial<Entry>) =>
    setEntries((prev) => prev.map((entry) => (entry.key === key ? { ...entry, ...update } : entry)))

  const pick = async (files: FileList | null) => {
    const picked = await Promise.all(
      [...(files ?? [])].map(async (file, idx) => ({
        key: `${Date.now()}-${idx}-${file.name}`,
        name: file.name,
        content: await file.text(),
      })),
    )
    setEntries((prev) => [...prev, ...picked])
    await Promise.all(
      picked.map((entry) =>
        previewNativeFile(api, entry.content).then(
          (preview) => patch(entry.key, { preview }),
          (err: unknown) => patch(entry.key, { error: err instanceof Error ? err.message : String(err) }),
        ),
      ),
    )
  }

  const run = async (entry: Entry) => {
    if (!entry.preview) return
    patch(entry.key, { importing: true, error: undefined })
    try {
      const imported = await api.import(entry.preview.source, entry.content, cwd)
      patch(entry.key, {
        importing: false,
        preview: { ...entry.preview, sessionID: imported.session.id },
      })
      onImported(imported)
    } catch (err) {
      patch(entry.key, { importing: false, error: err instanceof Error ? err.message : String(err) })
    }
  }

  return createPortal(
    <div className="fixed inset-0" style={{ zIndex: LAYER.dialog }}>
      <div className="absolute inset-0 z-0 bg-black/30" onMouseDown={onClose} />
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Import CLI history"
        onMouseDown={(event) => event.stopPropagation()}
        className="absolute z-[1] left-1/2 top-[14%] flex max-h-[70vh] w-[min(560px,calc(100vw-24px))] -translate-x-1/2 flex-col gap-3 overflow-y-auto rounded-lg border border-content/10 bg-background-base dark:bg-content/5 p-4 shadow-xl backdrop-blur-xl"
      >
        <div className="flex flex-col gap-1">
          <h2 className="text-[13px] font-medium leading-tight text-content">Import CLI history</h2>
          <p className="text-[12px] leading-snug text-content/55">
            Choose Claude Code or Codex transcript files (.jsonl). Only the files you choose are read; the server
            imports their text.
          </p>
        </div>
        <input
          type="file"
          multiple
          accept=".jsonl,.json,.txt"
          aria-label="Transcript files"
          onChange={(event) => void pick(event.target.files)}
          className="text-[12px] text-content/70"
        />
        {entries.map((entry) => (
          <div key={entry.key} className="flex flex-col gap-1 rounded-md border border-content/10 p-2">
            <div className="flex items-center justify-between gap-2">
              <span className="truncate text-[12px] font-medium text-content">
                {entry.preview?.title ?? entry.name}
              </span>
              {entry.preview ? (
                <button
                  type="button"
                  disabled={entry.importing}
                  onClick={() => void run(entry)}
                  className="rounded-md bg-content/10 px-2 py-1 text-[12px] text-content hover:bg-content/15 disabled:opacity-50"
                >
                  {entry.preview.sessionID ? "Open" : entry.importing ? "Importing…" : "Import"}
                </button>
              ) : null}
            </div>
            {entry.preview ? (
              <>
                <p className="text-[11px] text-content/55">
                  {nativeSourceLabel(entry.preview.source)} · {entry.preview.messages} messages ·{" "}
                  {Math.max(1, Math.round(entry.preview.bytes / 1024))} KB
                  {entry.preview.sessionID ? " · Already imported" : ""}
                </p>
                <ul className="list-disc pl-4 text-[11px] leading-snug text-content/45">
                  {nativeCapabilityLines(entry.preview).map((line) => (
                    <li key={line}>{line}</li>
                  ))}
                </ul>
              </>
            ) : null}
            {entry.error ? (
              <p role="alert" className="text-[11px] text-red-300">
                {entry.name}: {entry.error}
              </p>
            ) : null}
            {!entry.preview && !entry.error ? <p className="text-[11px] text-content/45">Reading…</p> : null}
          </div>
        ))}
        <div className="flex justify-end">
          <button
            ref={closeRef}
            type="button"
            onClick={onClose}
            className="rounded-md px-3 py-1.5 text-[12px] text-content/70 hover:bg-content/8 hover:text-content"
          >
            Close
          </button>
        </div>
      </div>
    </div>,
    document.body,
  )
}
