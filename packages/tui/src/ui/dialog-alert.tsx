import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog } from "./dialog"

export type DialogAlertProps = {
  title: string
  message: string
  onConfirm?: () => void
}

export function DialogAlert(props: DialogAlertProps) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")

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
  return (
    <DialogFrame
      title={props.title}
      footer={
        <DialogHints
          hints={[
            ["enter", "ok"],
            ["esc", "close"],
          ]}
        />
      }
    >
      <text fg={theme.text.base} wrapMode="word">
        {props.message}
      </text>
    </DialogFrame>
  )
}
