import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog } from "./dialog"
import { createStore } from "solid-js/store"
import { For } from "solid-js"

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
  const [store, setStore] = createStore({
    active: "confirm" as "confirm" | "cancel",
  })

  function choose(choice: "confirm" | "cancel") {
    if (choice === "confirm") props.onConfirm?.()
    if (choice === "cancel") props.onCancel?.()
    dialog.clear()
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      {
        bind: "y",
        title: "Yes",
        group: "Dialog",
        run: () => choose("confirm"),
      },
      {
        bind: "n",
        title: "No",
        group: "Dialog",
        run: () => choose("cancel"),
      },
      {
        bind: "return",
        title: "Confirm dialog selection",
        group: "Dialog",
        run: () => choose(store.active),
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

  return (
    <DialogFrame
      title={props.title}
      gap={1}
      footer={
        <DialogHints
          hints={[
            ["←/→", "choose"],
            ["enter", "select"],
            ["esc", "close"],
          ]}
        />
      }
    >
      <text fg={theme.text.base} wrapMode="word">
        {props.message}
      </text>
      <box flexDirection="row" flexWrap="wrap" gap={1}>
        <For each={["confirm", "cancel"] as const}>
          {(choice) => {
            const active = () => store.active === choice
            const key = choice === "confirm" ? "y" : "n"
            const label = () => props.label?.[choice]?.toLowerCase() ?? (choice === "confirm" ? "yes" : "no")
            return (
              <box
                paddingLeft={1}
                paddingRight={1}
                backgroundColor={active() ? theme.background.action.primary.focused : undefined}
                onMouseMove={() => setStore("active", choice)}
                onMouseUp={() => choose(choice)}
              >
                <text fg={active() ? theme.text.action.primary.focused : theme.text.muted}>
                  {key} {label()}
                </text>
              </box>
            )
          }}
        </For>
      </box>
    </DialogFrame>
  )
}
