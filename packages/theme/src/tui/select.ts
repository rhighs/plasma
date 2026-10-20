import { selectThemeMode } from "@supercode/schema/theme-resolve"
import type { Mode, ThemeDefinition, ThemeDocument } from "./index.js"

export { selectThemeMode, supportsThemeMode, themeModes } from "@supercode/schema/theme-resolve"

export function selectTheme(document: ThemeDocument, mode?: Mode): ThemeDefinition {
  return selectThemeMode(document, mode).theme
}
