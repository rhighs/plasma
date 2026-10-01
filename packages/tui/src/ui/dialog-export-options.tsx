import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, type DialogContext } from "./dialog"
import { createStore } from "solid-js/store"
import { For, Show } from "solid-js"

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

  const activate = (active: Active = store.active) => {
    setStore("active", active)
    if (active === "markdown" || active === "json") {
      setStore("format", active)
      return
    }
    if (active === "thinking") setStore("thinking", !store.thinking)
    if (active === "tools") setStore("tools", !store.tools)
    if (active === "sanitize") setStore("sanitize", !store.sanitize)
    if (active === "copy" || active === "export") confirm(active)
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
        run: () => activate(),
      },
    ],
  }))

  const selectFormat = (format: ExportFormat) => {
    setStore("format", format)
    setStore("active", format)
  }

  const row = (active: Active, label: string, value?: string) => (
    <box
      paddingLeft={1}
      paddingRight={1}
      flexDirection="row"
      justifyContent="space-between"
      backgroundColor={store.active === active ? theme.background.action.primary.focused : undefined}
      onMouseMove={() => setStore("active", active)}
      onMouseUp={() => activate(active)}
    >
      <text fg={store.active === active ? theme.text.action.primary.focused : theme.text.base}>{label}</text>
      <Show when={value}>
        <text fg={theme.text.muted}>{value}</text>
      </Show>
    </box>
  )

  return (
    <DialogFrame
      title="export session"
      footer={
        <DialogHints
          hints={[
            ["tab", "move"],
            ["enter", "select"],
            ["esc", "close"],
          ]}
        />
      }
    >
      <text fg={theme.text.muted}>format</text>
      <For each={["markdown", "json"] as const}>
        {(format) => (
          <box
            paddingLeft={1}
            paddingRight={1}
            flexDirection="row"
            justifyContent="space-between"
            backgroundColor={store.active === format ? theme.background.action.primary.focused : undefined}
            onMouseMove={() => setStore("active", format)}
            onMouseUp={() => selectFormat(format)}
          >
            <text fg={store.active === format ? theme.text.action.primary.focused : theme.text.base}>{format}</text>
            <text fg={theme.text.muted}>{store.format === format ? "selected" : ""}</text>
          </box>
        )}
      </For>
      <Show when={store.format === "markdown"}>
        {row("thinking", "include thinking", store.thinking ? "yes" : "no")}
        {row("tools", "include tools", store.tools ? "yes" : "no")}
      </Show>
      <Show when={store.format === "json"}>
        {row("sanitize", "sanitize sensitive data", store.sanitize ? "yes" : "no")}
      </Show>
      <text fg={theme.text.muted}>action</text>
      <For each={["copy", "export"] as const}>{(action) => row(action, action)}</For>
    </DialogFrame>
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
