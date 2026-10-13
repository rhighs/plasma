import { useKeyboard, useTerminalDimensions } from "@opentui/solid"
import { useTheme } from "../context/theme"

export function PluginRouteMissing(props: { id: string; name: string; onHome: () => void }) {
  const theme = useTheme()
  const dimensions = useTerminalDimensions()

  useKeyboard((event) => {
    if (event.name !== "return") return
    event.preventDefault()
    event.stopPropagation()
    props.onHome()
  })

  const gutter = () => (dimensions().width >= 60 ? 2 : 1)
  const width = () => Math.min(72, Math.max(1, dimensions().width - gutter() * 2))

  return (
    <box
      width="100%"
      height="100%"
      flexDirection="column"
      paddingLeft={gutter()}
      paddingRight={gutter()}
      paddingTop={1}
    >
      <box width={width()} flexDirection="column" alignItems="flex-start" gap={1}>
        <text>
          <span style={{ fg: theme.text.identity }}>›</span>
          <span style={{ fg: theme.text.muted }}> supercode</span>
        </text>
        <box flexDirection="column">
          <text fg={theme.text.feedback.warning.base}>plugin route unavailable</text>
          <text fg={theme.text.muted}>the plugin for this view is not installed, disabled, or failed to load</text>
        </box>
        <box width="100%" border={["top"]} borderColor={theme.border.base}>
          <text>
            <span style={{ fg: theme.text.muted }}>route </span>
            <span style={{ fg: theme.text.base }}>
              {props.id}/{props.name}
            </span>
          </text>
        </box>
        <box onMouseUp={props.onHome}>
          <text fg={theme.text.action.primary.base}>enter return home</text>
        </box>
      </box>
    </box>
  )
}
