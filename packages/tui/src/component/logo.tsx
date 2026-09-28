import { TextAttributes } from "@opentui/core"
import { For, Show } from "solid-js"
import { useTheme } from "../context/theme"
import { mark, markRow, name, wordmark } from "../logo"

export const logoWidth = wordmark[0].length + 3

export function Logo(props: { compact?: boolean; version?: string }) {
  const theme = useTheme()

  return (
    <Show
      when={!props.compact}
      fallback={
        <text selectable={false}>
          <span style={{ fg: theme.hue.accent[200] }}>{mark}</span>
          <span style={{ fg: theme.text.base, bold: true }}> {name}</span>
          <Show when={props.version}>
            <span style={{ fg: theme.text.muted }}> · {props.version}</span>
          </Show>
        </text>
      }
    >
      <box flexShrink={0}>
        <For each={wordmark}>
          {(line, idx) => (
            <box flexDirection="row">
              <text fg={theme.hue.accent[200]} selectable={false}>
                {idx() === markRow ? `${mark}  ` : "   "}
              </text>
              <text fg={theme.text.base} attributes={TextAttributes.BOLD} selectable={false}>
                {line}
              </text>
            </box>
          )}
        </For>
      </box>
    </Show>
  )
}
