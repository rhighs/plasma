import type { DiagramCanvas } from "../core/canvas.js"
import { DIAGRAM_FADE_STEPS, numberedStyleKeys, type DiagramFadeStep } from "../core/color/style.js"

export type FlowchartBaseCellStyle =
  | "node"
  | "nodeBorder"
  | "database"
  | "databaseBorder"
  | "edge"
  | "label"
  | "group"
  | "groupLabel"
export type FlowchartNodeEdgeFadeStyle = `nodeEdgeFade${DiagramFadeStep}`
export type FlowchartDatabaseEdgeFadeStyle = `databaseEdgeFade${DiagramFadeStep}`
export type FlowchartEdgeFadeStyle = FlowchartNodeEdgeFadeStyle | FlowchartDatabaseEdgeFadeStyle
export type FlowchartCellStyle = FlowchartBaseCellStyle | FlowchartEdgeFadeStyle
export interface FlowchartCellMetadata {
  attributes?: number
}
export type FlowchartGrid = DiagramCanvas<FlowchartCellStyle, FlowchartCellMetadata>

export const NODE_EDGE_FADE_STYLES = numberedStyleKeys("nodeEdgeFade", DIAGRAM_FADE_STEPS)
export const DATABASE_EDGE_FADE_STYLES = numberedStyleKeys("databaseEdgeFade", DIAGRAM_FADE_STEPS)
