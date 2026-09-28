import { RGBA, TextAttributes } from "@opentui/core"
import { For, Show, type JSX } from "solid-js"
import { useTheme } from "../../context/theme"
import { Locale } from "../../util/locale"

export function Row(props: {
  label: string
  width: number
  value: string
  active: boolean
  changed?: boolean
  pending?: boolean
  badge?: string
  error?: string
  edit?: JSX.Element
  onMouseUp?: () => void
}) {
  const theme = useTheme()
  const fg = () => (props.active ? theme.text.action.primary.focused : theme.text.base)
  return (
    <box
      flexDirection="row"
      flexShrink={0}
      paddingRight={1}
      backgroundColor={props.active ? theme.background.action.primary.focused : RGBA.fromInts(0, 0, 0, 0)}
      onMouseUp={props.onMouseUp}
    >
      <text flexShrink={0} wrapMode="none" fg={fg()} attributes={props.active ? TextAttributes.BOLD : undefined}>
        {(props.active ? "▸ " : "  ") + Locale.truncate(props.label, props.width).padEnd(props.width) + "  "}
      </text>
      <Show
        when={props.edit}
        fallback={
          <text flexShrink={1} wrapMode="none" fg={fg()}>
            {props.value}
          </text>
        }
      >
        {props.edit}
      </Show>
      <Show when={props.pending}>
        <text flexShrink={0} wrapMode="none" fg={theme.text.muted}>
          {" saving…"}
        </text>
      </Show>
      <Show when={props.changed}>
        <text flexShrink={0} wrapMode="none" fg={theme.text.formfield.selected}>
          {" ●"}
        </text>
      </Show>
      <Show when={props.error}>
        <text flexShrink={1} wrapMode="none" fg={theme.text.feedback.error.base}>
          {"  " + props.error}
        </text>
      </Show>
      <Show when={!props.error && props.badge}>
        <text flexShrink={1} wrapMode="none" fg={theme.text.feedback.warning.base}>
          {"  " + props.badge}
        </text>
      </Show>
    </box>
  )
}

export function Rail(props: { groups: readonly string[]; current?: string; onSelect: (group: string) => void }) {
  const theme = useTheme()
  const width = () => Math.max(...props.groups.map((group) => group.length)) + 4
  return (
    <box flexShrink={0} width={width()} border={["right"]} borderColor={theme.border.base}>
      <For each={props.groups}>
        {(group) => (
          <text
            wrapMode="none"
            fg={group === props.current ? theme.text.formfield.selected : theme.text.muted}
            attributes={group === props.current ? TextAttributes.BOLD : undefined}
            onMouseUp={() => props.onSelect(group)}
          >
            {(group === props.current ? "▸ " : "  ") + group}
          </text>
        )}
      </For>
    </box>
  )
}
