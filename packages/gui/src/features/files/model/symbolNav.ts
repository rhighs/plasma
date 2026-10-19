import { isConflictError, type LspQueryInput, type LspResult } from "@supercode/client"
import { codeIntelTransport } from "./codeIntelTransport"

export type SymbolOp = "definition" | "references"

export type SymbolItem = {
  path: string
  line: number
  column: number
  text?: string
}

export type SymbolOutcome =
  | { kind: "jump"; item: SymbolItem; server?: string }
  | { kind: "list"; op: SymbolOp; items: SymbolItem[]; semantic: boolean; server?: string; reason?: string }
  | { kind: "empty"; op: SymbolOp; semantic: boolean; reason?: string }
  | { kind: "stale" }
  | { kind: "error"; message: string }

export type SymbolQuery = (input: Omit<LspQueryInput, "location">, signal: AbortSignal) => Promise<LspResult>

export type SymbolRequest = {
  op: SymbolOp
  file: string
  line: number
  column: number
  text: string
}

export async function resolveSymbol(
  query: SymbolQuery,
  req: SymbolRequest,
  signal: AbortSignal,
): Promise<SymbolOutcome> {
  const out = await query(
    { op: req.op, file: req.file, line: req.line, character: req.column, text: req.text },
    signal,
  ).then(
    (val) => ({ val }),
    (err: unknown) => ({ err }),
  )
  if (signal.aborted) return { kind: "stale" }
  if ("err" in out)
    return isConflictError(out.err) ? { kind: "stale" } : { kind: "error", message: errorMessage(out.err) }
  const res = out.val
  const items = res.items.map((item) => ({
    path: item.path,
    line: item.line,
    column: item.character,
    ...(item.text ? { text: item.text } : {}),
  }))
  const reason = res.reason
  if (items.length === 0) return { kind: "empty", op: req.op, semantic: res.semantic, ...(reason ? { reason } : {}) }
  const first = items[0]
  if (req.op === "definition" && res.semantic && items.length === 1 && first)
    return { kind: "jump", item: first, ...(res.server ? { server: res.server } : {}) }
  return {
    kind: "list",
    op: req.op,
    items,
    semantic: res.semantic,
    ...(res.server ? { server: res.server } : {}),
    ...(reason ? { reason } : {}),
  }
}

function errorMessage(err: unknown) {
  if (err instanceof Error) return err.message
  if (typeof err === "object" && err !== null && "message" in err && typeof err.message === "string") return err.message
  return "Symbol lookup failed"
}

export type NavPoint = { path: string; line: number; column: number }

export type NavHistory = {
  push(from: NavPoint): void
  back(cur: NavPoint): NavPoint | undefined
  forward(cur: NavPoint): NavPoint | undefined
}

export function createNavHistory(limit = 100): NavHistory {
  const past: NavPoint[] = []
  let future: NavPoint[] = []
  return {
    push(from) {
      const last = past[past.length - 1]
      if (last && last.path === from.path && last.line === from.line && last.column === from.column) return
      past.push(from)
      if (past.length > limit) past.shift()
      future = []
    },
    back(cur) {
      const prev = past.pop()
      if (!prev) return undefined
      future.push(cur)
      return prev
    },
    forward(cur) {
      const next = future.pop()
      if (!next) return undefined
      past.push(cur)
      return next
    },
  }
}

export const navHistory = createNavHistory()

export const queryServerSymbols =
  (directory: string): SymbolQuery =>
  (input, signal) =>
    codeIntelTransport().lspQuery(directory, input, signal)

export function symbolEmptyMessage(out: Extract<SymbolOutcome, { kind: "empty" }>) {
  const what = out.op === "definition" ? "definition" : "references"
  return out.semantic ? `No ${what} found` : `No ${what} found. ${out.reason ?? "No language server answered."}`
}
