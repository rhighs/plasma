export type TuiSlashParity =
  | { kind: "composer"; name: string }
  | { kind: "surface"; file: string; marker: string }
  | { kind: "exempt"; reason: string }
  | { kind: "gap"; ticket: string; reason: string }

const surface = (file: string, marker: string): TuiSlashParity => ({ kind: "surface", file, marker })
const exempt = (reason: string): TuiSlashParity => ({ kind: "exempt", reason })
const gap = (reason: string): TuiSlashParity => ({ kind: "gap", ticket: "END-1198", reason })

export const TUI_SLASH_PARITY: Record<string, TuiSlashParity> = {
  compact: { kind: "composer", name: "compact" },
  goal: { kind: "composer", name: "goal" },
  btw: { kind: "composer", name: "btw" },
  codex: surface("features/sessions/ui/ModelPicker.tsx", "ModelPicker"),
  claude: surface("features/sessions/ui/ModelPicker.tsx", "ModelPicker"),
  new: surface("features/sessions/ui/EmptySession.tsx", "EmptySession"),
  sessions: surface("app/shell/Sidebar.tsx", "Sidebar"),
  open: surface("app/shell/ProjectRail.tsx", "ProjectRail"),
  cd: surface("app/shell/ProjectRail.tsx", "ProjectRail"),
  models: surface("features/sessions/ui/ModelPicker.tsx", "ModelPicker"),
  variants: surface("features/sessions/ui/ModelSettings.tsx", "ModelSettings"),
  connect: surface("features/providers/ui/ConnectProviderDialog.tsx", "ConnectProviderDialog"),
  settings: surface("features/settings/ui/SettingsView.tsx", "SettingsView"),
  status: surface("features/self-inspect/ui/SelfInspect.tsx", "SelfInspect"),
  themes: surface("features/settings/ui/SettingsView.tsx", "SettingsView"),
  skills: surface("features/skills/ui/SkillPicker.tsx", "SkillPicker"),
  worktrees: surface("features/source-control/ui/WorktreesPage.tsx", "WorktreesPage"),
  terminal: surface("features/terminal/ui/ProjectTerminalDock.tsx", "ProjectTerminalDock"),
  rename: surface("app/shell/Sidebar.tsx", "Rename"),
  search: surface("features/sessions/ui/TranscriptFind.tsx", "TranscriptFind"),
  context: surface("features/sessions/ui/ContextMeter.tsx", "ContextMeter"),
  diff: surface("features/source-control/ui/WorkingTreeDiff.tsx", "WorkingTreeDiff"),
  review: surface("features/sessions/ui/SessionReview.tsx", "SessionReview"),
  ultracode: surface("features/sessions/ui/UltracodeControl.tsx", "UltracodeControl"),
  channel: surface("features/conversations/ui/ConversationsPage.tsx", "ConversationsPage"),
  conversations: surface("features/conversations/ui/ConversationsPage.tsx", "ConversationsPage"),
  clear: exempt("Terminal screen reset; the GUI starts a fresh session through new."),
  editor: exempt("Opens $EDITOR from a terminal; the GUI composer is a native text area."),
  debug: exempt("Terminal debug overlay; diagnostics live under status."),
  help: exempt("Terminal command list; the GUI exposes the slash picker and menus."),
  exit: exempt("Terminal process exit; the GUI window owns its lifecycle."),
  restart: exempt("Restarts the TUI process; the GUI reconnects to the server on its own."),
  agents: gap("Agent selection has no GUI picker yet."),
  reload: gap("Config reload has no GUI action yet."),
  plugins: gap("Plugin management has no GUI surface yet."),
  watch: gap("Server-backed watchers have no GUI surface yet."),
  share: gap("Share has no GUI action yet."),
  unshare: gap("Unshare has no GUI action yet."),
  copy: gap("Transcript copy has no GUI action yet."),
  export: gap("Transcript export has no GUI action yet."),
  timeline: gap("Message timeline has no GUI surface yet."),
  fork: gap("Fork exists on the transport only; no GUI action yet."),
  undo: gap("Undo has no GUI action yet."),
  redo: gap("Redo has no GUI action yet."),
  "save-agent": gap("Saving an agent has no GUI action yet."),
  "save-agent-global": gap("Saving a global agent has no GUI action yet."),
}

export const RUNTIME_SETTINGS_SURFACE = ["agents", "csp", "model", "model_tiers"] as const
