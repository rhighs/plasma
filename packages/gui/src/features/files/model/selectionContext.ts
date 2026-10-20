import { formatEditorSelectionReference } from "./editorSelection"

export type SelectionSide = "old" | "new"

export type SelectionLine = {
  mark: "+" | "-" | " "
  side: SelectionSide
  num: number
  text: string
}

export type SelectionAnchor = {
  path: string
  scope?: string
  side: SelectionSide
  startLine: number
  endLine: number
  lines: SelectionLine[]
}

export type SelectionLookup = (side: SelectionSide, num: number) => string | undefined

export type DiffSelectionLine = {
  kind: "add" | "del" | "context" | "hunk"
  text: string
  oldNumber: number | null
  newNumber: number | null
}

export function diffSelectionAnchor(
  path: string,
  rows: readonly DiffSelectionLine[],
  scope?: string,
): SelectionAnchor | null {
  const lines = rows.flatMap((row): SelectionLine[] => {
    if (row.kind === "hunk") return []
    if (row.kind === "del") {
      return row.oldNumber == null ? [] : [{ mark: "-", side: "old", num: row.oldNumber, text: row.text }]
    }
    if (row.newNumber == null) return []
    return [{ mark: row.kind === "add" ? "+" : " ", side: "new", num: row.newNumber, text: row.text }]
  })
  if (!lines.some((l) => l.text.trim())) return null
  const side = lines.every((l) => l.side === "old") ? "old" : "new"
  const nums = lines.filter((l) => l.side === side).map((l) => l.num)
  return { path, scope, side, startLine: Math.min(...nums), endLine: Math.max(...nums), lines }
}

export function isAnchorStale(anchor: SelectionAnchor, lookup: SelectionLookup): boolean {
  return anchor.lines.some((l) => lookup(l.side, l.num) !== l.text)
}

export function anchorKey(anchor: SelectionAnchor): string {
  return [anchor.scope ?? "", anchor.path, anchor.side, anchor.startLine, anchor.endLine].join("\0")
}

export function formatSelectionContext(anchor: SelectionAnchor, comment: string): string {
  const ref = formatEditorSelectionReference(anchor)
  const meta = [anchor.side === "old" ? "old side" : null, anchor.scope].filter(Boolean).join(", ")
  const head = meta ? `${ref} [${meta}]` : ref
  const quote = anchor.lines.map((l) => `> ${l.mark}${l.text}`.trimEnd()).join("\n")
  const body = comment.replace(/\r\n?/g, "\n").trim()
  return [head, quote, body].filter(Boolean).join("\n\n")
}
