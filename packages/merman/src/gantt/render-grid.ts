import type { DiagramCanvas } from "../core/canvas.js"
import type { GanttCellStyle } from "./types.js"

export type GanttGrid = DiagramCanvas<GanttCellStyle>

export function renderGanttGridText(grid: GanttGrid): string {
  return grid.toString({ trimBottom: true })
}
