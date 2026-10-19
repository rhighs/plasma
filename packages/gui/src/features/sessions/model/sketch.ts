import { MAX_EMBED_BYTES } from "./attachments"

export const SKETCH_WIDTH = 960
export const SKETCH_HEIGHT = 640
export const SKETCH_NAME = "sketch.png"
const ERASE_RADIUS = 12

export type SketchPoint = [number, number]

export type SketchStroke = {
  pts: SketchPoint[]
  size: number
  color: string
}

export type SketchState = {
  strokes: SketchStroke[]
  undo: SketchStroke[][]
  redo: SketchStroke[][]
}

export const emptySketch = (): SketchState => ({ strokes: [], undo: [], redo: [] })

export const sketchEmpty = (s: SketchState): boolean => s.strokes.length === 0

const commit = (s: SketchState, strokes: SketchStroke[]): SketchState => ({
  strokes,
  undo: [...s.undo, s.strokes],
  redo: [],
})

export const addStroke = (s: SketchState, stroke: SketchStroke): SketchState =>
  stroke.pts.length === 0 ? s : commit(s, [...s.strokes, stroke])

export const eraseAt = (s: SketchState, pt: SketchPoint): SketchState => {
  const keep = s.strokes.filter(
    (st) => !st.pts.some((p) => Math.hypot(p[0] - pt[0], p[1] - pt[1]) <= ERASE_RADIUS + st.size / 2),
  )
  return keep.length === s.strokes.length ? s : commit(s, keep)
}

export const clearSketch = (s: SketchState): SketchState => (s.strokes.length === 0 ? s : commit(s, []))

export const undoSketch = (s: SketchState): SketchState => {
  const prev = s.undo[s.undo.length - 1]
  if (!prev) return s
  return { strokes: prev, undo: s.undo.slice(0, -1), redo: [...s.redo, s.strokes] }
}

export const redoSketch = (s: SketchState): SketchState => {
  const next = s.redo[s.redo.length - 1]
  if (!next) return s
  return { strokes: next, undo: [...s.undo, s.strokes], redo: s.redo.slice(0, -1) }
}

export const paintSketch = (ctx: CanvasRenderingContext2D, strokes: SketchStroke[], background: string): void => {
  ctx.fillStyle = background
  ctx.fillRect(0, 0, SKETCH_WIDTH, SKETCH_HEIGHT)
  ctx.lineCap = "round"
  ctx.lineJoin = "round"
  strokes.forEach((st) => {
    ctx.strokeStyle = st.color
    ctx.fillStyle = st.color
    ctx.lineWidth = st.size
    const first = st.pts[0]
    if (st.pts.length === 1) {
      ctx.beginPath()
      ctx.arc(first[0], first[1], st.size / 2, 0, Math.PI * 2)
      ctx.fill()
      return
    }
    ctx.beginPath()
    ctx.moveTo(first[0], first[1])
    st.pts.slice(1).forEach((p) => ctx.lineTo(p[0], p[1]))
    ctx.stroke()
  })
}

export const sketchFile = async (canvas: HTMLCanvasElement): Promise<File> => {
  const blob = await new Promise<Blob | null>((res) => canvas.toBlob(res, "image/png"))
  if (!blob) throw new Error("Could not export the sketch as an image.")
  if (blob.size > MAX_EMBED_BYTES) {
    throw new Error(
      `The sketch is ${Math.ceil(blob.size / 1048576)} MB, over the ${MAX_EMBED_BYTES / 1048576} MB attachment limit.`,
    )
  }
  return new File([blob], SKETCH_NAME, { type: "image/png" })
}
