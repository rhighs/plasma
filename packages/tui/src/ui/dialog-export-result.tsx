import { useTerminalDimensions } from "@opentui/solid"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, useDialog, type DialogContext } from "./dialog"

export function DialogExportResult(props: { path: string; onClose?: () => void }) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()

  const close = () => {
    props.onClose?.()
    dialog.clear()
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      {
        bind: "return",
        title: "Close export result",
        group: "Dialog",
        run: close,
      },
    ],
  }))

  return (
    <box paddingLeft={2} paddingRight={2} paddingBottom={1}>
      <text fg={theme.text.muted}>session exported</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <text fg={theme.text.base}>{props.path}</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <DialogHints hints={[["enter", "close"], ["esc", "close"]]} />
    </box>
  )
}

DialogExportResult.show = (dialog: DialogContext, path: string) =>
  new Promise<void>((resolve) => {
    dialog.replace(() => <DialogExportResult path={path} onClose={resolve} />, resolve)
  })
