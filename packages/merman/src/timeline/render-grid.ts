import type { DiagramCanvas } from "../core/canvas.js"
import type { TimelineCellStyle } from "./types.js"

export type TimelineGrid = DiagramCanvas<TimelineCellStyle>

export function renderTimelineGridText(grid: TimelineGrid): string {
  return grid.toString({ trimBottom: true })
}
