import { useEffect, useRef, useState, type PointerEvent } from "react"
import {
  SKETCH_HEIGHT,
  SKETCH_WIDTH,
  addStroke,
  clearSketch,
  emptySketch,
  eraseAt,
  paintSketch,
  redoSketch,
  sketchEmpty,
  sketchFile,
  undoSketch,
  type SketchPoint,
  type SketchState,
  type SketchStroke,
} from "../model/sketch"

type Props = {
  onSubmit: (file: File) => void | Promise<void>
  onCancel: () => void
}

type Tool = "pen" | "erase"

const INK = "#111111"
const PAPER = "#ffffff"

export function SketchDialog({ onSubmit, onCancel }: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const [state, setState] = useState<SketchState>(emptySketch)
  const [live, setLive] = useState<SketchStroke | null>(null)
  const [tool, setTool] = useState<Tool>("pen")
  const [err, setErr] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    const ctx = canvasRef.current?.getContext("2d")
    if (!ctx) return
    paintSketch(ctx, live && tool === "pen" ? [...state.strokes, live] : state.strokes, PAPER)
  }, [state.strokes, live, tool])

  const point = (e: PointerEvent<HTMLCanvasElement>): SketchPoint => {
    const box = e.currentTarget.getBoundingClientRect()
    const w = box.width || SKETCH_WIDTH
    const h = box.height || SKETCH_HEIGHT
    return [((e.clientX - box.left) * SKETCH_WIDTH) / w, ((e.clientY - box.top) * SKETCH_HEIGHT) / h]
  }

  const down = (e: PointerEvent<HTMLCanvasElement>) => {
    e.currentTarget.setPointerCapture?.(e.pointerId)
    const pt = point(e)
    setErr(null)
    setLive({ pts: [pt], size: 4, color: INK })
    if (tool === "erase") setState((s) => eraseAt(s, pt))
  }

  const move = (e: PointerEvent<HTMLCanvasElement>) => {
    if (!live) return
    const pt = point(e)
    if (tool === "erase") {
      setState((s) => eraseAt(s, pt))
      return
    }
    setLive({ ...live, pts: [...live.pts, pt] })
  }

  const up = () => {
    if (!live) return
    if (tool === "pen") setState((s) => addStroke(s, live))
    setLive(null)
  }

  const submit = async () => {
    const canvas = canvasRef.current
    if (!canvas || busy) return
    setBusy(true)
    setErr(null)
    try {
      await onSubmit(await sketchFile(canvas))
    } catch (reason) {
      setErr(reason instanceof Error ? reason.message : String(reason))
      setBusy(false)
    }
  }

  const btn =
    "rounded-md border border-content/15 px-2.5 py-1 text-[12px] text-content hover:bg-content/10 disabled:opacity-40"

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Draw a sketch"
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel()
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
    >
      <div className="flex max-h-full w-full max-w-3xl flex-col gap-2 rounded-xl border border-content/15 bg-surface p-3">
        <div className="flex flex-wrap items-center gap-1.5">
          <button type="button" aria-pressed={tool === "pen"} className={btn} onClick={() => setTool("pen")}>
            Pen
          </button>
          <button type="button" aria-pressed={tool === "erase"} className={btn} onClick={() => setTool("erase")}>
            Eraser
          </button>
          <button type="button" className={btn} disabled={state.undo.length === 0} onClick={() => setState(undoSketch)}>
            Undo
          </button>
          <button type="button" className={btn} disabled={state.redo.length === 0} onClick={() => setState(redoSketch)}>
            Redo
          </button>
          <button type="button" className={btn} disabled={sketchEmpty(state)} onClick={() => setState(clearSketch)}>
            Clear
          </button>
        </div>
        <canvas
          ref={canvasRef}
          width={SKETCH_WIDTH}
          height={SKETCH_HEIGHT}
          role="img"
          aria-label="Sketch canvas"
          onPointerDown={down}
          onPointerMove={move}
          onPointerUp={up}
          onPointerCancel={up}
          className="min-h-0 w-full touch-none rounded-md border border-content/15 bg-white"
        />
        {err ? (
          <p role="alert" className="text-[12px] text-red-400">
            {err}
          </p>
        ) : null}
        <div className="flex justify-end gap-1.5">
          <button type="button" className={btn} onClick={onCancel}>
            Cancel
          </button>
          <button type="button" className={btn} disabled={sketchEmpty(state) || busy} onClick={() => void submit()}>
            Attach sketch
          </button>
        </div>
      </div>
    </div>
  )
}
