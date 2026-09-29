import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, useDialog } from "./dialog"
import { sheetGutter } from "./layout"
import { useTerminalDimensions } from "@opentui/solid"

export type DialogAlertProps = {
  title: string
  message: string
  onConfirm?: () => void
}

export function DialogAlert(props: DialogAlertProps) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      {
        bind: "return",
        title: "Confirm alert",
        group: "Dialog",
        run: () => {
          props.onConfirm?.()
          dialog.clear()
        },
      },
    ],
  }))
  const gutter = () => sheetGutter(dimensions().width)
  return (
    <box paddingLeft={gutter()} paddingRight={gutter()}>
       <text fg={theme.text.muted}>{props.title.toLowerCase()}</text>
       <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <text fg={theme.text.base} wrapMode="word">
        {props.message}
      </text>
       <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
       <box>
        <DialogHints
          hints={[
            ["enter", "ok"],
            ["esc", "close"],
          ]}
        />
      </box>
    </box>
  )
}
