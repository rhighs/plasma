import { Show } from "solid-js"
import { useTheme } from "../context/theme"
import { mark } from "../logo"
import { sheetGutter } from "../ui/layout"
import { useTerminalDimensions } from "@opentui/solid"

export function SystemStatus(props: { label: string; detail?: string; slot?: number }) {
  const theme = useTheme()
  const dimensions = useTerminalDimensions()

  return (
    <box
      position="absolute"
      zIndex={10_000}
      left={0}
      right={0}
      bottom={(props.slot ?? 0) * 2}
      flexDirection="column"
      backgroundColor={theme.background.base}
    >
      <text fg={theme.border.base} wrapMode="none">
        {"─".repeat(dimensions().width)}
      </text>
      <box
        paddingLeft={sheetGutter(dimensions().width)}
        paddingRight={sheetGutter(dimensions().width)}
        flexDirection="row"
      >
        <text fg={theme.text.feedback.info.base} flexShrink={0}>
          {mark} {props.label}
        </text>
        <Show when={props.detail}>
          {(detail) => (
            <text fg={theme.text.muted} wrapMode="none" truncate>
              {" · "}
              {detail()}
            </text>
          )}
        </Show>
      </box>
    </box>
  )
}
