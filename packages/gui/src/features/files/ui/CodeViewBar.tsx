import { Eye, Pin, RotateCcw } from "../../../shared/ui/icons"
import { displayPath } from "../../../shared/lib/paths"
import type { CodeViewState } from "../model/codeView"

type Props = {
  state: CodeViewState
  cwd: string
  onFollow: (on: boolean) => void
  onPin: (on: boolean) => void
  onRestore: () => void
}

const BTN =
  "flex size-6 items-center justify-center rounded-md text-content/60 outline-none ring-accent/40 hover:bg-content/10 focus-visible:ring-2 disabled:opacity-30 aria-pressed:bg-content/10 aria-pressed:text-content"

export function CodeViewBar({ state, cwd, onFollow, onPin, onRestore }: Props) {
  if (!state.shown && state.follow && !state.pinned) return null
  return (
    <div
      role="toolbar"
      aria-label="Agent code view"
      className="pointer-events-auto fixed bottom-10 right-4 z-40 flex max-w-80 items-center gap-1 rounded-xl border border-stroke bg-background-base/95 py-1 pl-3 pr-1 text-[12px] text-content shadow-lg"
    >
      <span className="min-w-0 flex-1 truncate" title={state.reason ?? state.shown}>
        {state.reason ?? (state.shown ? displayPath(state.shown, cwd) : "Agent code view")}
      </span>
      <button
        type="button"
        aria-label="Follow agent"
        aria-pressed={state.follow}
        title={state.follow ? "Following the agent. Click to stop." : "Not following. Click to follow the agent."}
        onClick={() => onFollow(!state.follow)}
        className={BTN}
      >
        <Eye className="size-3.5" strokeWidth={1.75} />
      </button>
      <button
        type="button"
        aria-label="Pin panel"
        aria-pressed={state.pinned}
        title={
          state.pinned ? "Panel pinned. Click to let the agent change it." : "Pin the panel against agent changes."
        }
        onClick={() => onPin(!state.pinned)}
        className={BTN}
      >
        <Pin className="size-3.5" strokeWidth={1.75} />
      </button>
      <button
        type="button"
        aria-label="Restore previous layout"
        title="Restore the layout from before the agent's last change"
        disabled={!state.canRestore}
        onClick={onRestore}
        className={BTN}
      >
        <RotateCcw className="size-3.5" strokeWidth={1.75} />
      </button>
    </div>
  )
}
