export type ShortcutSurface = {
  readonly id: string
  readonly label: string
  /** Shown when the command is registered but has no key binding, e.g. its slash command. */
  readonly fallback?: string
  /** A stable discovery hint, shown even when the command is disabled in the current mode. */
  readonly always?: boolean
}

export type ShortcutLookup = {
  get(id: string): string | undefined
  has(id: string): boolean
  reachable(id: string): boolean
}

/**
 * The shortcuts both the help sheet and the prompt hint line advertise. Rows render only when
 * the command is registered and either bound or has a fallback, so neither surface can drift
 * from the live keymap. The hint line keeps its long-standing leading run and reveals the
 * newer review, thinking and interrupt hints only when the width allows; those newer hints are
 * state-dependent, so they appear only while the command is reachable in the current mode.
 */
export const SHORTCUT_SURFACES: readonly ShortcutSurface[] = [
  { id: "command.palette.show", label: "commands", always: true },
  { id: "agents.focus", label: "agents", always: true },
  { id: "mcp.list", label: "mcp servers", fallback: "/mcps", always: true },
  { id: "model.list", label: "models", always: true },
  { id: "session.list", label: "sessions", always: true },
  { id: "help.show", label: "help", always: true },
  { id: "review.open", label: "review" },
  { id: "session.toggle.thinking", label: "thinking" },
  { id: "session.interrupt", label: "interrupt" },
]

export function resolveShortcutSurfaces(surfaces: readonly ShortcutSurface[], shortcuts: ShortcutLookup) {
  return surfaces.flatMap((surface) => {
    if (!shortcuts.has(surface.id)) return []
    if (!surface.always && !shortcuts.reachable(surface.id)) return []
    const key = shortcuts.get(surface.id) ?? surface.fallback
    return key ? [{ id: surface.id, key, label: surface.label }] : []
  })
}
