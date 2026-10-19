import { expect, it } from "vitest"
import {
  addStroke,
  clearSketch,
  emptySketch,
  eraseAt,
  redoSketch,
  sketchEmpty,
  sketchFile,
  undoSketch,
  type SketchStroke,
} from "./sketch"
import { MAX_EMBED_BYTES } from "./attachments"

const stroke = (x: number): SketchStroke => ({
  pts: [
    [x, 10],
    [x + 5, 10],
  ],
  size: 4,
  color: "#111111",
})

it("undoes, redoes and drops redo history on a new stroke", () => {
  const a = addStroke(addStroke(emptySketch(), stroke(0)), stroke(100))
  expect(a.strokes).toHaveLength(2)
  const b = undoSketch(a)
  expect(b.strokes).toHaveLength(1)
  expect(redoSketch(b).strokes).toHaveLength(2)
  expect(addStroke(b, stroke(200)).redo).toHaveLength(0)
  expect(undoSketch(emptySketch())).toEqual(emptySketch())
})

it("erases only strokes near the point and clears undoably", () => {
  const a = addStroke(addStroke(emptySketch(), stroke(0)), stroke(300))
  const b = eraseAt(a, [2, 12])
  expect(b.strokes).toEqual([stroke(300)])
  expect(eraseAt(b, [600, 600])).toBe(b)
  const c = clearSketch(b)
  expect(sketchEmpty(c)).toBe(true)
  expect(undoSketch(c).strokes).toEqual([stroke(300)])
})

const canvasOf = (blob: Blob | null) =>
  ({ toBlob: (cb: (b: Blob | null) => void) => cb(blob) }) as unknown as HTMLCanvasElement

it("exports a png file and rejects failed or oversized exports", async () => {
  const file = await sketchFile(canvasOf(new Blob(["x"], { type: "image/png" })))
  expect(file.name).toBe("sketch.png")
  expect(file.type).toBe("image/png")
  await expect(sketchFile(canvasOf(null))).rejects.toThrow("Could not export")
  const big = { size: MAX_EMBED_BYTES + 1 } as Blob
  await expect(sketchFile(canvasOf(big))).rejects.toThrow("attachment limit")
})
