import { useTheme } from "../../../context/theme"
import type { SearchEntry, TabProps } from "../registry"

export const search: readonly SearchEntry[] = []

export function ProvidersTab(_props: TabProps) {
  const theme = useTheme()
  return <text fg={theme.text.muted}>Custom providers and connected integrations will be listed here.</text>
}
