import { Zap } from "../../../shared/ui/icons"
import type { UltracodeBadge } from "../model/ultracode"
import type { UltracodeState } from "../model/supercodeUltracode"

type Props = {
  state: UltracodeState
  badge?: UltracodeBadge
  onToggle: (on: boolean) => void
  onIgnore: () => void
}

export function UltracodeControl({ state, badge, onToggle, onIgnore }: Props) {
  const label = !state.known
    ? "Ultracode can be toggled once the session starts; the keyword works per prompt"
    : state.on
      ? "Ultracode on for this session"
      : "Ultracode off"
  return (
    <div className="flex shrink-0 items-center gap-1" data-ultracode>
      <button
        type="button"
        role="switch"
        aria-checked={state.on}
        aria-label="Ultracode, this session only"
        title={label}
        disabled={!state.known || state.busy}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => onToggle(!state.on)}
        className={`flex h-6.5 shrink-0 items-center gap-1 rounded-md border px-2 text-[11px] font-medium transition-[background-color,color,border-color] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-50 ${
          state.on ? "border-accent text-accent" : "border-current/20 text-content/65 hover:text-content"
        }`}
      >
        <Zap className="size-3" strokeWidth={1.8} />
        <span>{state.on ? "ultracode on" : "ultracode"}</span>
      </button>
      {badge ? (
        <button
          type="button"
          onMouseDown={(e) => e.preventDefault()}
          onClick={onIgnore}
          title={badge.hint === "ignore" ? "Ignore the keyword for this prompt" : "Use the keyword for this prompt"}
          className={`text-[11px] ${badge.tone === "activity" ? "text-accent" : "text-content/55"}`}
        >
          {badge.text} · {badge.hint}
        </button>
      ) : null}
      {state.error ? (
        <span role="status" className="max-w-56 truncate text-[11px] text-content/65" title={state.error}>
          {state.error}
        </span>
      ) : null}
    </div>
  )
}
