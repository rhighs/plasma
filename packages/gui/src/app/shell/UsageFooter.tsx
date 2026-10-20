import { Terminal } from "../../shared/ui/icons"
import { useRef, useState } from "react"
import { Popover } from "../../shared/ui/Popover"
import { runningTerminalChipLabel, type RunningTerminal } from "../../features/terminal/model/terminalTab"
import { MOD } from "../../platform/tauri/platform"

export function UsageFooter({
  terminals = [],
  terminalOpen = false,
  onToggleTerminal,
  onNewTerminal,
  onToggleProjectTerminal,
  projectTerminalActive = false,
  projectTerminalOpen = false,
}: {
  terminals?: RunningTerminal[]
  terminalOpen?: boolean
  onToggleTerminal?: (fileId: string) => void
  onNewTerminal?: () => void
  onToggleProjectTerminal?: () => void
  projectTerminalActive?: boolean
  projectTerminalOpen?: boolean
}) {
  const showTerminals = terminals.length > 0
  const showTerminalButton = Boolean(onNewTerminal || onToggleProjectTerminal)
  const terminalLabel = projectTerminalActive ? "Terminal" : `New Terminal (${MOD}\`)`
  const onTerminalClick = projectTerminalActive
    ? (onToggleProjectTerminal ?? onNewTerminal)
    : (onNewTerminal ?? onToggleProjectTerminal)
  const ariaLabel = showTerminals || showTerminalButton ? "Terminals" : undefined

  return (
    <footer
      aria-label={ariaLabel}
      className="flex h-7 shrink-0 items-center gap-1.5 overflow-x-auto border-t border-stroke px-3 text-[11px] text-content/55"
    >
      {showTerminals || showTerminalButton ? (
        <div className="ml-auto flex shrink-0 items-center gap-2">
          {showTerminals ? (
            <RunningTerminalChip terminals={terminals} open={terminalOpen} onToggle={onToggleTerminal} />
          ) : showTerminalButton ? (
            <button
              type="button"
              className={`inline-flex h-5 shrink-0 items-center gap-1.5 whitespace-nowrap rounded px-1.5 hover:bg-content/10 ${
                projectTerminalOpen ? "text-accent" : "text-content/40 hover:text-content"
              }`}
              aria-label={terminalLabel}
              aria-pressed={projectTerminalOpen}
              title={terminalLabel}
              onClick={onTerminalClick}
            >
              <Terminal className="size-3.5" strokeWidth={1.75} aria-hidden />
              <span>Terminal</span>
            </button>
          ) : null}
        </div>
      ) : null}
    </footer>
  )
}

function TerminalLiveMark() {
  return (
    <span className="terminal-live shrink-0" aria-hidden>
      <span className="terminal-live-bar" />
      <span className="terminal-live-bar" />
      <span className="terminal-live-bar" />
    </span>
  )
}

function RunningTerminalChip({
  terminals,
  open: panelOpen,
  onToggle,
}: {
  terminals: RunningTerminal[]
  open: boolean
  onToggle?: (fileId: string) => void
}) {
  const root = useRef<HTMLButtonElement>(null)
  const [menuOpen, setMenuOpen] = useState(false)
  const label = runningTerminalChipLabel(terminals)
  const many = terminals.length > 1
  const title = terminals.map((terminal) => `"${terminal.process}" in ${terminal.label}`).join("\n")
  const ariaLabel =
    terminals.length === 1
      ? panelOpen
        ? `Hide ${terminals[0]?.process}`
        : `Show ${terminals[0]?.process}`
      : panelOpen
        ? "Hide running terminals"
        : `${terminals.length} terminals are running processes`

  const toggle = (fileId: string) => {
    setMenuOpen(false)
    onToggle?.(fileId)
  }

  return (
    <>
      <button
        ref={root}
        type="button"
        className="inline-flex min-w-0 max-w-[16rem] items-center gap-1.5 whitespace-nowrap rounded px-1 -mx-1 hover:bg-content/10 hover:text-content"
        aria-label={ariaLabel}
        aria-pressed={panelOpen}
        aria-expanded={many && !panelOpen ? menuOpen : undefined}
        aria-haspopup={many && !panelOpen ? "menu" : undefined}
        title={title}
        onClick={() => {
          if (panelOpen || !many) {
            const target = terminals[0]
            if (target) toggle(target.id)
            return
          }
          setMenuOpen((value) => !value)
        }}
      >
        <TerminalLiveMark />
        <span className="truncate font-mono text-[10px] tabular-nums">{label}</span>
      </button>
      {menuOpen && many && !panelOpen ? (
        <Popover
          anchor={root}
          side="top"
          align="end"
          autoFocus
          onDismiss={() => setMenuOpen(false)}
          role="menu"
          aria-label="Running terminals"
          className="min-w-[12rem] p-1"
        >
          {terminals.map((terminal) => (
            <button
              key={terminal.id}
              type="button"
              role="menuitem"
              className="flex h-7 w-full items-center gap-2 rounded-lg px-2 text-left text-[12px] leading-none text-content hover:bg-content/10"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => toggle(terminal.id)}
            >
              <span className="min-w-0 flex-1 truncate">{terminal.process}</span>
              <span className="max-w-[7rem] shrink-0 truncate text-[11px] text-content/40">{terminal.label}</span>
            </button>
          ))}
        </Popover>
      ) : null}
    </>
  )
}
