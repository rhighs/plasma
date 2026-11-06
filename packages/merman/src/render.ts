import { TextAttributes } from "./core/border.js"
import { DiagramCanvasSizeError, type DiagramCanvas } from "./core/canvas.js"
import { detectMermaidDiagram } from "./detect.js"
import { MermaidSyntaxError, type MermaidDiagramKind } from "./diagnostics.js"
import { drawFlowchartDiagramGrid } from "./flowchart/drawing.js"
import { parseMermaidFlowchartDiagram } from "./flowchart/parser.js"
import { drawGanttDiagramGrid } from "./gantt/drawing.js"
import { parseMermaidGanttDiagram } from "./gantt/parser.js"
import { drawGitGraphDiagramGrid } from "./gitgraph/drawing.js"
import { parseMermaidGitGraphDiagram } from "./gitgraph/parser.js"
import { drawSequenceDiagramGrid } from "./sequence/drawing.js"
import { parseMermaidSequenceDiagram } from "./sequence/parser.js"
import { drawStateDiagramGrid } from "./state/drawing.js"
import { parseMermaidStateDiagram } from "./state/parser.js"
import { drawTimelineDiagramGrid } from "./timeline/drawing.js"
import { parseMermaidTimelineDiagram } from "./timeline/parser.js"

export interface MermaidRun {
  readonly text: string
  readonly style?: string
  readonly bold?: boolean
  readonly italic?: boolean
}

export interface MermaidRender {
  readonly kind: MermaidDiagramKind
  readonly lines: ReadonlyArray<ReadonlyArray<MermaidRun>>
}

export function renderMermaid(source: string, width: number): MermaidRender | undefined {
  const kind = detectMermaidDiagram(source)
  if (!kind) return undefined
  const layoutMaxWidth = Math.min(120, Math.max(1, Math.trunc(width)))

  try {
    return { kind, lines: draw(kind, source, layoutMaxWidth) }
  } catch (err) {
    if (err instanceof DiagramCanvasSizeError) return undefined
    if (!(err instanceof MermaidSyntaxError)) throw err
    return recover(kind, source, err, layoutMaxWidth)
  }
}

function recover(
  kind: MermaidDiagramKind,
  source: string,
  err: MermaidSyntaxError,
  layoutMaxWidth: number,
): MermaidRender | undefined {
  const lines = source.split("\n")
  if (err.lineNumber <= 2 || lines.slice(err.lineNumber).some((line) => line.trim())) return undefined

  try {
    const rendered = draw(kind, lines.slice(0, err.lineNumber - 1).join("\n"), layoutMaxWidth)
    return rendered.length ? { kind, lines: rendered } : undefined
  } catch (err) {
    if (err instanceof MermaidSyntaxError || err instanceof DiagramCanvasSizeError) return undefined
    throw err
  }
}

function draw(kind: MermaidDiagramKind, source: string, layoutMaxWidth: number): MermaidRun[][] {
  switch (kind) {
    case "flowchart":
      return runs(
        drawFlowchartDiagramGrid(parseMermaidFlowchartDiagram(source), { compact: true, layoutMaxWidth }),
        true,
        true,
      )
    case "gitGraph":
      return runs(drawGitGraphDiagramGrid(parseMermaidGitGraphDiagram(source)), false, true)
    case "gantt":
      return runs(drawGanttDiagramGrid(parseMermaidGanttDiagram(source), { layoutMaxWidth }), false, true)
    case "sequence":
      return runs(drawSequenceDiagramGrid(parseMermaidSequenceDiagram(source), { compact: true }), false, false)
    case "state":
      return runs(drawStateDiagramGrid(parseMermaidStateDiagram(source), { layoutMaxWidth }), true, true)
    case "timeline":
      return runs(drawTimelineDiagramGrid(parseMermaidTimelineDiagram(source)), false, true)
  }
}

function runs<Style extends string, Metadata extends { attributes?: number }>(
  grid: DiagramCanvas<Style, Metadata>,
  trimTop: boolean,
  trimBottom: boolean,
): MermaidRun[][] {
  const lines: MermaidRun[][] = [[]]
  grid.forEachRun(
    (run) => {
      const attributes = run.cell.attributes ?? 0
      lines[lines.length - 1]!.push({
        text: run.text,
        ...(run.style ? { style: run.style } : {}),
        ...(attributes & TextAttributes.BOLD ? { bold: true } : {}),
        ...(attributes & TextAttributes.ITALIC ? { italic: true } : {}),
      })
    },
    () => lines.push([]),
    { key: (cell) => [cell.style, cell.attributes], trimTop, trimBottom },
  )
  const trimmed = lines.map(trimEnd)
  return trimmed.some((line) => line.length) ? trimmed : []
}

function trimEnd(line: MermaidRun[]): MermaidRun[] {
  const end = line.findLastIndex((run) => run.text.trim())
  if (end < 0) return []
  const last = line[end]!
  return [...line.slice(0, end), { ...last, text: last.text.trimEnd() }]
}
