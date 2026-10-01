import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints } from "../ui/dialog"
import { useData } from "../context/data"
import { For, Match, Switch, Show, createMemo } from "solid-js"

export function DialogStatus() {
  const data = useData()
  const theme = useTheme().surface("dialog")

  const mcp = createMemo(() => data.location.mcp.server.list() ?? [])
  const color = (status: string) => {
    if (status === "connected") return theme.text.feedback.success.base
    if (status === "failed") return theme.text.feedback.error.base
    if (status === "needs_auth") return theme.text.feedback.warning.base
    return theme.text.muted
  }
  return (
    <DialogFrame title="status" gap={1} footer={<DialogHints hints={[["esc", "close"]]} />}>
      <Show when={mcp().length > 0} fallback={<text fg={theme.text.muted}>no mcp servers configured</text>}>
        <box gap={1}>
          <text fg={theme.text.muted}>
            mcp · {mcp().length} server{mcp().length === 1 ? "" : "s"}
          </text>
          <For each={mcp()}>
            {(item) => (
              <box flexDirection="row" gap={1}>
                <text flexShrink={0} style={{ fg: color(item.status.status) }}>
                  •
                </text>
                <text fg={theme.text.base} wrapMode="word" flexGrow={1} minWidth={0}>
                  {item.name}{" "}
                  <span style={{ fg: theme.text.muted }}>
                    <Switch fallback={item.status.status.replaceAll("_", " ")}>
                      <Match when={item.status.status === "connected"}>connected</Match>
                      <Match when={item.status.status === "failed" && item.status}>{(val) => val().error}</Match>
                      <Match when={item.status.status === "disabled"}>disabled in configuration</Match>
                      <Match when={item.status.status === "needs_auth" && item.status}>
                        {(val) => `needs authentication: ${val().error}`}
                      </Match>
                    </Switch>
                  </span>
                </text>
              </box>
            )}
          </For>
        </box>
      </Show>
    </DialogFrame>
  )
}
