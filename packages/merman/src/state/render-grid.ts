import type { DiagramCanvas } from "../core/canvas.js"
import type { StateCellStyle } from "./types.js"

export type StateGrid = DiagramCanvas<StateCellStyle>

export function renderStateGridText(grid: StateGrid): string {
  return grid.toString({ trimTop: true, trimBottom: true })
}
