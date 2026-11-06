import type { DiagramCanvas } from "../core/canvas.js"
import type { GitGraphCellStyle } from "./types.js"

export type GitGraphGrid = DiagramCanvas<GitGraphCellStyle>

export function renderGitGraphGridText(grid: GitGraphGrid): string {
  return grid.toString({ trimBottom: true })
}
