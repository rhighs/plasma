import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogHints, type DialogContext } from "./dialog"
import { createStore } from "solid-js/store"
import { For, Show } from "solid-js"
import { useTerminalDimensions } from "@opentui/solid"

export type ExportFormat = "markdown" | "json"

export type DialogExportOptionsProps = {
  defaultThinking: boolean
  onConfirm?: (options: {
    action: "copy" | "export"
    format: ExportFormat
    thinking: boolean
    tools: boolean
    sanitize: boolean
  }) => void
  onCancel?: () => void
}

type Active = ExportFormat | "thinking" | "tools" | "sanitize" | "copy" | "export"

export function DialogExportOptions(props: DialogExportOptionsProps) {
  const theme = useTheme().surface("dialog")
  const dimensions = useTerminalDimensions()
  const [store, setStore] = createStore({
    format: "markdown" as ExportFormat,
    thinking: props.defaultThinking,
    tools: true,
    sanitize: false,
    active: "markdown" as Active,
  })

  const confirm = (action: "copy" | "export") =>
    props.onConfirm?.({
      action,
      format: store.format,
      thinking: store.thinking,
      tools: store.tools,
      sanitize: store.sanitize,
    })

  const activate = () => {
    if (store.active === "markdown" || store.active === "json") {
      setStore("format", store.active)
      return
    }
    if (store.active === "thinking") setStore("thinking", !store.thinking)
    if (store.active === "tools") setStore("tools", !store.tools)
    if (store.active === "sanitize") setStore("sanitize", !store.sanitize)
    if (store.active === "copy" || store.active === "export") confirm(store.active)
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      {
        bind: "tab",
        title: "Next export option",
        group: "Dialog",
        run: () => {
          const order: Active[] =
            store.format === "markdown"
              ? ["markdown", "json", "thinking", "tools", "copy", "export"]
              : ["markdown", "json", "sanitize", "copy", "export"]
          setStore("active", order[(order.indexOf(store.active) + 1) % order.length])
        },
      },
      {
        bind: "return",
        title: "Select export option",
        group: "Dialog",
        run: activate,
      },
    ],
  }))

  const selectFormat = (format: ExportFormat) => {
    setStore("format", format)
    setStore("active", format)
  }

  return (
    <box paddingLeft={2} paddingRight={2} paddingBottom={1}>
      <text fg={theme.text.muted}>export session</text>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <text fg={theme.text.muted}>format</text>
      <For each={["markdown", "json"] as const}>{(format) => (
        <box backgroundColor={store.active === format ? theme.background.action.primary.focused : theme.background.base} onMouseUp={() => selectFormat(format)}>
          <text fg={theme.text.base}>{format}{store.format === format ? " · selected" : ""}</text>
        </box>
      )}</For>
      <Show when={store.format === "markdown"}>
        <box backgroundColor={store.active === "thinking" ? theme.background.action.primary.focused : theme.background.base} onMouseUp={() => { setStore("active", "thinking"); setStore("thinking", !store.thinking) }}>
          <text fg={theme.text.base}>include thinking <span style={{ fg: theme.text.muted }}>{store.thinking ? "yes" : "no"}</span></text>
        </box>
        <box backgroundColor={store.active === "tools" ? theme.background.action.primary.focused : theme.background.base} onMouseUp={() => { setStore("active", "tools"); setStore("tools", !store.tools) }}>
          <text fg={theme.text.base}>include tools <span style={{ fg: theme.text.muted }}>{store.tools ? "yes" : "no"}</span></text>
        </box>
      </Show>
      <Show when={store.format === "json"}>
        <box backgroundColor={store.active === "sanitize" ? theme.background.action.primary.focused : theme.background.base} onMouseUp={() => { setStore("active", "sanitize"); setStore("sanitize", !store.sanitize) }}>
          <text fg={theme.text.base}>sanitize sensitive data <span style={{ fg: theme.text.muted }}>{store.sanitize ? "yes" : "no"}</span></text>
        </box>
      </Show>
      <For each={["copy", "export"] as const}>{(action) => (
        <box backgroundColor={store.active === action ? theme.background.action.primary.focused : theme.background.base} onMouseUp={() => confirm(action)}>
          <text fg={theme.text.base}>{action}</text>
        </box>
      )}</For>
      <text fg={theme.border.base} wrapMode="none">{"─".repeat(dimensions().width)}</text>
      <DialogHints hints={[["tab", "move"], ["enter", "pick"], ["esc", "close"]]} />
    </box>
  )
}

DialogExportOptions.show = (dialog: DialogContext, defaultThinking: boolean) => {
  return new Promise<{
    action: "copy" | "export"
    format: ExportFormat
    thinking: boolean
    tools: boolean
    sanitize: boolean
  } | null>((resolve) => {
    dialog.replace(
      () => (
        <DialogExportOptions
          defaultThinking={defaultThinking}
          onConfirm={(options) => resolve(options)}
          onCancel={() => resolve(null)}
        />
      ),
      () => resolve(null),
    )
  })
}
