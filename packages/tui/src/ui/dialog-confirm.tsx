import { TextAttributes } from "@opentui/core"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, useDialog } from "./dialog"
import { sheetGutter } from "./layout"
import { useTerminalDimensions } from "@opentui/solid"
import { createStore } from "solid-js/store"
import { For } from "solid-js"
import { Locale } from "../util/locale"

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
    <box paddingLeft={gutter()} paddingRight={gutter()}>
      <text fg={theme.text.muted}>{props.title}</text>
      <text fg={theme.text.base} wrapMode="word">
        {props.message}
      </text>
      <box flexDirection="row" gap={3} paddingTop={1}>
        <For each={["confirm", "cancel"] as const}>
          {(key) => (
            <text
              fg={key === store.active ? theme.hue.accent[200] : theme.text.muted}
              attributes={key === store.active ? TextAttributes.BOLD : undefined}
              onMouseUp={() => {
                if (key === "confirm") props.onConfirm?.()
                if (key === "cancel") props.onCancel?.()
                dialog.clear()
              }}
            >
              {(key === store.active ? "› " : "  ") + Locale.titlecase(props.label?.[key] ?? key)}
            </text>
          )}
        </For>
      </box>
      <box paddingTop={1}>
        <DialogHints
          hints={[
            ["←→", "choose"],
            ["enter", (props.label?.[store.active] ?? store.active).toLowerCase()],
            ["esc", "cancel"],
          ]}
        />
      </box>
    </box>
  )
}
