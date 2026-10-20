import type { RGBA } from "@opentui/core"
import type { ResolvedTheme } from "@supercode/theme/tui"
import type { Mark } from "./format"

export const accent = (theme: ResolvedTheme): RGBA => theme.text.activity

export function tone(theme: ResolvedTheme, mark: Mark): RGBA {
  if (mark === "active") return accent(theme)
  if (mark === "failed") return theme.text.feedback.error.base
  if (mark === "done") return theme.text.base
  return theme.text.muted
}
