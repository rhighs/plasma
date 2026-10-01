import type { BoxRenderable } from "@opentui/core"
import { createMemo, createSignal, For, Show } from "solid-js"
import { Keymap } from "../../context/keymap"
import { useTheme } from "../../context/theme"
import { stringWidth } from "../../util/string-width"

export type PromptHint = {
  readonly id: string
  readonly key: string
  readonly label: string
}

export function promptHintsText(hints: readonly PromptHint[]) {
  return hints.map((hint) => `${hint.key} ${hint.label}`).join(" · ")
}

/** Keeps the longest leading run of hints that fits the available width. */
export function promptHints(hints: readonly PromptHint[], width: number) {
  const visible: PromptHint[] = []
  for (const hint of hints) {
    if (stringWidth(promptHintsText([...visible, hint])) > width) break
    visible.push(hint)
  }
  return visible
}

type Hint = {
  readonly id: string
  readonly label: string
  /** Shown when the command has no key binding, e.g. its slash command. */
  readonly fallback?: string
}

const HINTS: readonly Hint[] = [
  { id: "command.palette.show", label: "commands" },
  { id: "agents.focus", label: "agents" },
  { id: "mcp.list", label: "mcp servers", fallback: "/mcps" },
  { id: "model.list", label: "models" },
  { id: "session.list", label: "sessions" },
  { id: "help.show", label: "help" },
]

/** The commands line under the status bar: key hints for seeing and doing things. */
export function PromptHints() {
  const theme = useTheme()
  const keymap = Keymap.use()
  const shortcuts = Keymap.useShortcuts()
  const [width, setWidth] = createSignal(0)
  const hints = createMemo(() =>
    promptHints(
      HINTS.flatMap((hint) => {
        const key = shortcuts.get(hint.id) || hint.fallback
        return key ? [{ id: hint.id, key, label: hint.label }] : []
      }),
      Math.max(0, width() - 1),
    ),
  )
  return (
    <box
      width="100%"
      height={hints().length > 0 ? undefined : 0}
      flexDirection="row"
      onSizeChange={function (this: BoxRenderable) {
        const next = this.width
        queueMicrotask(() => setWidth(next))
      }}
    >
      <For each={hints()}>
        {(hint, index) => (
          <text wrapMode="none" flexShrink={0} onMouseUp={() => keymap.dispatch(hint.id)}>
            <Show when={index() > 0}>
              <span style={{ fg: theme.border.base }}>{" · "}</span>
            </Show>
            <span style={{ fg: theme.text.base }}>{hint.key}</span>
            <span style={{ fg: theme.text.muted }}>{` ${hint.label}`}</span>
          </text>
        )}
      </For>
    </box>
  )
}
