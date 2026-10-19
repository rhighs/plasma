import { createLazyMermaidPlugin } from "../editor/mermaidPlugin"

export type DiagramScheme = "light" | "dark"

export type DiagramResult = { ok: true; svg: string } | { ok: false; error: string }

const mermaid = createLazyMermaidPlugin({
  config: { startOnLoad: false, securityLevel: "strict", suppressErrorRendering: true },
})

let seq = 0

export const isDiagramPath = (path: string): boolean => /\.(mmd|mermaid)$/i.test(path)

export const renderDiagram = async (src: string, scheme: DiagramScheme): Promise<DiagramResult> => {
  if (!src.trim()) return { ok: false, error: "Empty diagram" }
  seq += 1
  return mermaid
    .getMermaid({ theme: scheme === "light" ? "default" : "dark" })
    .render(`diagram-${seq}`, src)
    .then((res): DiagramResult => ({ ok: true, svg: res.svg }))
    .catch((err: unknown): DiagramResult => ({ ok: false, error: err instanceof Error ? err.message : String(err) }))
}

export const diagramAskText = (rel: string, src: string): string =>
  `Edit the Mermaid diagram in ${rel}. Keep it valid Mermaid. Current source:\n\n\`\`\`mermaid\n${src.trim()}\n\`\`\``

export const diagramSketchText = (rel: string): string =>
  `Turn the attached sketch into a Mermaid diagram and write it to ${rel}.`
