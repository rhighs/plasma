import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, useDialog } from "./dialog"
import { sheetGutter } from "./layout"
import { useTerminalDimensions } from "@opentui/solid"
import { createStore } from "solid-js/store"

export type DialogConfirmProps = {
  title: string
  message: string
  onConfirm?: () => void
  onCancel?: () => void
  label?: {
    confirm?: string
    cancel?: string
  }
}

export function DialogConfirm(props: DialogConfirmProps) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()
  const [store, setStore] = createStore({
    active: "confirm" as "confirm" | "cancel",
  })

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      {
        bind: "y",
        title: "Yes",
        group: "Dialog",
        run: () => { props.onConfirm?.(); dialog.clear() },
      },
      {
        bind: "n",
        title: "No",
        group: "Dialog",
        run: () => { props.onCancel?.(); dialog.clear() },
      },
      {
        bind: "return",
        title: "Confirm dialog selection",
        group: "Dialog",
        run: () => {
          if (store.active === "confirm") props.onConfirm?.()
          if (store.active === "cancel") props.onCancel?.()
          dialog.clear()
        },
      },
      {
        bind: "left",
        title: "Previous dialog option",
        group: "Dialog",
        run: () => {
          setStore("active", store.active === "confirm" ? "cancel" : "confirm")
        },
      },
      {
        bind: "right",
        title: "Next dialog option",
        group: "Dialog",
        run: () => {
          setStore("active", store.active === "confirm" ? "cancel" : "confirm")
        },
      },
    ],
  }))
  const gutter = () => sheetGutter(dimensions().width)
  return (
    <box paddingLeft={gutter()} paddingRight={gutter()} paddingBottom={1}>
      <text fg={theme.text.muted}>{props.title.toLowerCase()}</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <box flexDirection="row" flexWrap="wrap" gap={2}>
        <text fg={theme.text.base} wrapMode="word">{props.message}</text>
        <text fg={theme.text.muted} onMouseUp={() => { props.onConfirm?.(); dialog.clear() }}>{`y ${props.label?.confirm?.toLowerCase() ?? "yes"}`}</text>
        <text fg={theme.text.muted}>·</text>
        <text fg={theme.text.muted} onMouseUp={() => { props.onCancel?.(); dialog.clear() }}>{`n ${props.label?.cancel?.toLowerCase() ?? "no"}`}</text>
      </box>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <DialogHints hints={[["enter", (props.label?.[store.active] ?? store.active).toLowerCase()], ["esc", "close"]]} />
    </box>
  )
}
