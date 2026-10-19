import { X } from "../../../shared/ui/icons"
import { displayPath } from "../../../shared/lib/paths"
import { symbolEmptyMessage, type SymbolItem, type SymbolOutcome, type SymbolOp } from "../model/symbolNav"

export type SymbolPanelState =
  | { status: "loading"; op: SymbolOp }
  | { status: "done"; outcome: Exclude<SymbolOutcome, { kind: "jump" }> }

export function SymbolResults({
  state,
  cwd,
  onSelect,
  onClose,
}: {
  state: SymbolPanelState | null
  cwd: string
  onSelect: (item: SymbolItem) => void
  onClose: () => void
}) {
  if (!state) return null
  const title = (op: SymbolOp) => (op === "definition" ? "Definitions" : "References")
  return (
    <section
      aria-label="Symbol results"
      className="flex max-h-48 shrink-0 flex-col border-t border-stroke bg-background-base text-[12px] text-content"
      onKeyDown={(event) => {
        if (event.key === "Escape") onClose()
      }}
    >
      <header className="flex h-6 shrink-0 items-center gap-2 border-b border-stroke px-2.5 text-content/60">
        {state.status === "loading" ? (
          <span role="status">Looking up {state.op === "definition" ? "definition" : "references"}…</span>
        ) : state.outcome.kind === "list" ? (
          <span>
            {title(state.outcome.op)} ({state.outcome.items.length})
            {state.outcome.semantic ? ` · ${state.outcome.server ?? "language server"}` : null}
          </span>
        ) : (
          <span role="status">{header(state.outcome)}</span>
        )}
        <button
          type="button"
          aria-label="Close symbol results"
          onClick={onClose}
          className="ml-auto flex size-5 items-center justify-center rounded text-content/50 hover:bg-content/10"
        >
          <X className="size-3" strokeWidth={1.75} />
        </button>
      </header>
      {state.status === "done" && state.outcome.kind === "list" && !state.outcome.semantic ? (
        <p role="note" className="shrink-0 border-b border-stroke px-2.5 py-1 text-content/60">
          Text matches only, not semantically verified{state.outcome.reason ? `. ${state.outcome.reason}` : ""}
        </p>
      ) : null}
      {state.status === "done" && state.outcome.kind === "list" ? (
        <ul className="min-h-0 flex-1 overflow-auto">
          {state.outcome.items.map((item) => (
            <li key={`${item.path}:${item.line}:${item.column}`}>
              <button
                type="button"
                onClick={() => onSelect(item)}
                className="flex w-full items-baseline gap-2 px-2.5 py-0.5 text-left hover:bg-content/5"
              >
                <span className="shrink-0 font-mono text-content/80">
                  {displayPath(item.path, cwd)}:{item.line}:{item.column}
                </span>
                {item.text ? <span className="min-w-0 truncate font-mono text-content/50">{item.text}</span> : null}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  )
}

function header(outcome: Exclude<SymbolOutcome, { kind: "jump" } | { kind: "list" }>) {
  if (outcome.kind === "empty") return symbolEmptyMessage(outcome)
  if (outcome.kind === "stale") return "Result discarded: the file changed while the lookup was running"
  return outcome.message
}
