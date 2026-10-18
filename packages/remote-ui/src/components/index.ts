/**
 * The shared pieces the screens are assembled from. Every one of them reads the
 * theme rather than a colour literal, and every interactive one is at least 44
 * points tall so the phone build is not a desktop layout with a smaller font.
 */
export { Button, Chip, Divider, Row, TextField } from "./primitives.js"
export type { ButtonProps, ChipProps, TextFieldProps } from "./primitives.js"
export { ConnectionStatusLine, EmptyState, ErrorState, LoadingState, Note } from "./states.js"
export type { ConnectionState, EmptyStateProps } from "./states.js"
export { MachineChip, MachineStrip, PresenceDot, machineStatusLabel } from "./machines.js"
export type { MachineChipProps, MachineStripProps } from "./machines.js"
export { SessionGroupsView, SessionRow } from "./sessions.js"
export type { SessionGroupsViewProps, SessionRowProps } from "./sessions.js"
export { Screen } from "./screen.js"
export type { ScreenProps } from "./screen.js"
export { Composer } from "./composer.js"
export type {
  AccessOption,
  ComposerCapabilities,
  ComposerMode,
  ComposerProps,
  QueueAction,
  QueuedPrompt,
} from "./composer.js"
