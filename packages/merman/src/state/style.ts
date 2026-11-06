import { numberedStyleKeys } from "../core/color/style.js"
import type { NoteConnectorRampStyle, StateDepartureRampStyle } from "./types.js"

const STATE_RAMP_STEPS = [1, 2, 3] as const
export const NOTE_CONNECTOR_RAMP_STYLES = numberedStyleKeys(
  "noteConnectorRamp",
  STATE_RAMP_STEPS,
) satisfies readonly NoteConnectorRampStyle[]
export const STATE_DEPARTURE_RAMP_STYLES = numberedStyleKeys(
  "stateDepartureRamp",
  STATE_RAMP_STEPS,
) satisfies readonly StateDepartureRampStyle[]
