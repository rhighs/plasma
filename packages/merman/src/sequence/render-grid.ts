import type { DiagramCanvas } from "../core/canvas.js"
import type { SequenceCellStyle } from "./types.js"

export type SequenceGrid = DiagramCanvas<SequenceCellStyle>

export function renderSequenceGridText(grid: SequenceGrid): string {
  return grid.toString()
}
