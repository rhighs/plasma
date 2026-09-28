import { useTheme } from "../../context/theme"
import type { SearchEntry, TabProps } from "./registry"

export const search: readonly SearchEntry[] = []

export function McpTab(_props: TabProps) {
  const theme = useTheme()
  return <text fg={theme.text.muted}>MCP servers will be listed here.</text>
}
