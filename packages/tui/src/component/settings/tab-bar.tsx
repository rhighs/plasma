import { For } from "solid-js"
import { useTheme } from "../../context/theme"
import type { Tab } from "./registry"

export function TabBar(props: { tabs: readonly Tab[]; current: number; onSelect: (idx: number) => void }) {
  const theme = useTheme()
  return (
    <box flexDirection="row" flexShrink={0} overflow="hidden">
      <For each={props.tabs}>
        {(tab, idx) => {
          const active = () => idx() === props.current
          return (
            <text
              flexShrink={0}
              wrapMode="none"
              fg={active() ? theme.text.action.primary.focused : theme.text.muted}
              onMouseUp={() => props.onSelect(idx())}
            >
              {` ${tab.title.toLowerCase()} `}
            </text>
          )
        }}
      </For>
    </box>
  )
}
