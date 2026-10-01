import { createMemo, createSignal, For } from "solid-js"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog } from "../ui/dialog"
import { useRoute } from "../context/route"
import { useLocal } from "../context/local"
import { unconfirmedCopy, useClipboard } from "../context/clipboard"
import { useToast } from "../ui/toast"
import { describeOS, describeTerminal } from "../util/system"
import { useTuiApp } from "../context/runtime"

export function DialogDebug() {
  const theme = useTheme().surface("dialog")
  const dialog = useDialog()
  const route = useRoute()
  const local = useLocal()
  const clipboard = useClipboard()
  const toast = useToast()
  const app = useTuiApp()
  const [copied, setCopied] = createSignal(false)

  dialog.setSize("large")

  const entries = createMemo(() => {
    const model = local.model.current()
    return [
      { label: "Version", value: `${app.version} (${app.channel})` },
      { label: "Date", value: new Date().toISOString() },
      { label: "OS", value: describeOS() },
      { label: "Terminal", value: describeTerminal() },
      { label: "Session ID", value: route.data.type === "session" ? route.data.sessionID : "n/a" },
      { label: "Model", value: model ? `${model.providerID}/${model.modelID}` : "n/a" },
    ]
  })

  const copy = () => {
    const text = entries()
      .map((entry) => `${entry.label}: ${entry.value}`)
      .join("\n")
    void clipboard
      .write(text)
      .then((result) => {
        if (result !== "copied") return toast.show(unconfirmedCopy)
        setCopied(true)
        toast.show({ message: "Debug info copied to clipboard", variant: "info" })
      })
      .catch(toast.error)
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [{ bind: "return", title: "Copy debug info", group: "Dialog", run: copy }],
  }))

  return (
    <DialogFrame
      title="debug"
      gap={1}
      footer={
        <box flexDirection="row" justifyContent="space-between" flexWrap="wrap">
          <box onMouseUp={copy}>
            <DialogHints
              hints={[
                ["enter", copied() ? "copied" : "copy"],
                ["esc", "close"],
              ]}
            />
          </box>
          <text fg={theme.text.muted}>include with a bug report</text>
        </box>
      }
    >
      {/* No click-to-copy here: releasing a mouse selection must trigger the
          global copy-on-select so users can copy a single value, e.g. the session id. */}
      <box>
        <For each={entries()}>
          {(entry) => (
            <box flexDirection="row" gap={1}>
              <text flexShrink={0} fg={theme.text.muted}>
                {entry.label.toLowerCase().padEnd(10)}
              </text>
              <text fg={theme.text.base} wrapMode="word">
                {entry.value}
              </text>
            </box>
          )}
        </For>
      </box>
    </DialogFrame>
  )
}
