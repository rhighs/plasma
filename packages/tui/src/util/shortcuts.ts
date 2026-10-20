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
  /** Keys whose binding starts with the leader token, in binding order. */
  leader(id: string): readonly string[]
}

/** Help sheet rows: registered commands that are bound or have a fallback, so the sheet tracks the live keymap. */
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

/** Session header buttons, in the order they give up their columns in a narrow pane. */
export const PRIMARY_SURFACES: readonly ShortcutSurface[] = [
  { id: "session.new", label: "new", always: true },
  { id: "command.palette.show", label: "commands", always: true },
  { id: "session.list", label: "sessions", always: true },
  { id: "agents.focus", label: "agents", always: true },
  { id: "model.list", label: "models", always: true },
  { id: "review.open", label: "review" },
  { id: "help.show", label: "help", always: true },
]
