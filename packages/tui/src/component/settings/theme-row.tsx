import { TextAttributes } from "@opentui/core"
import { createSignal, For, onCleanup } from "solid-js"
import { Keymap } from "../../context/keymap"
import { useTheme, useThemes } from "../../context/theme"
import type { ScreenProps } from "./registry"
import { Row } from "./rows"

const builtins: Record<string, string> = {
  "supercode-dark": "Supercode Dark",
  "supercode-light": "Supercode Light",
  darkened: "Darkened",
  brightened: "Brightened",
}

export const themeLabel = (val: unknown) => builtins[String(val)] ?? String(val)

export function themeNames(all: Record<string, unknown>) {
  const fixed = Object.keys(builtins).filter((n) => n in all)
  const user = Object.keys(all)
    .filter((n) => !(n in builtins))
    .toSorted((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }))
  return [...fixed, ...user]
}

export function ThemeScreen(props: ScreenProps) {
  const themes = useThemes()
  const theme = useTheme()
  const list = themeNames(themes.all())
  const [idx, setIdx] = createSignal(Math.max(0, list.indexOf(themes.selected)))
  const width = Math.max(8, ...list.map((n) => themeLabel(n).length))

  onCleanup(() => themes.preview(undefined))

  function move(dir: number) {
    const next = (idx() + dir + list.length) % list.length
    setIdx(next)
    themes.preview(list[next])
  }

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous theme", group: "Settings", run: () => move(-1) },
      { bind: "down", title: "Next theme", group: "Settings", run: () => move(1) },
      {
        bind: "return",
        title: "Use theme",
        group: "Settings",
        run: () => {
          themes.set(list[idx()])
          props.close()
        },
      },
    ],
  }))

  return (
    <box flexGrow={1} minHeight={0}>
      <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
        {props.setting.label}
      </text>
      <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
        <For each={list}>
          {(name, i) => (
            <Row
              label={themeLabel(name)}
              width={width}
              value={name === themes.selected ? "●" : ""}
              active={i() === idx()}
              onMouseUp={() => move(i() - idx())}
            />
          )}
        </For>
      </scrollbox>
    </box>
  )
}
