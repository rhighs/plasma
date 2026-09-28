import { useTheme } from "../../context/theme"
import type { SearchEntry, TabProps } from "./registry"

export const search: readonly SearchEntry[] = []

export function HooksTab(_props: TabProps) {
  const theme = useTheme()
  return <text fg={theme.text.muted}>Hooks will be listed here.</text>
}
