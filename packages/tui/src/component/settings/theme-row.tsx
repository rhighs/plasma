import { TextAttributes } from "@opentui/core"
import { createSignal, For, onCleanup } from "solid-js"
import { Keymap } from "../../context/keymap"
import { useTheme, useThemes } from "../../context/theme"
import { BUILTIN_THEMES, themeName, type BuiltinTheme } from "../../theme"
import type { ScreenProps } from "./registry"
import { Row } from "./rows"

const labels: Record<BuiltinTheme, string> = {
  darkened: "Darkened",
  brightened: "Brightened",
  "ayu-dark": "Ayu Dark",
  "ayu-light": "Ayu Light",
  "ayu-mirage": "Ayu Mirage",
  "catppuccin-frappe": "Catppuccin Frappé",
  "catppuccin-latte": "Catppuccin Latte",
  "catppuccin-macchiato": "Catppuccin Macchiato",
  "catppuccin-mocha": "Catppuccin Mocha",
  dracula: "Dracula",
  "everforest-dark": "Everforest Dark",
  "everforest-light": "Everforest Light",
  "github-dark": "GitHub Dark",
  "github-light": "GitHub Light",
  "gruvbox-dark": "Gruvbox Dark",
  "gruvbox-light": "Gruvbox Light",
  "kanagawa-wave": "Kanagawa Wave",
  monokai: "Monokai",
  "night-owl": "Night Owl",
  nightfox: "Nightfox",
  nord: "Nord",
  "one-dark": "One Dark",
  "one-light": "One Light",
  "rose-pine": "Rosé Pine",
  "rose-pine-dawn": "Rosé Pine Dawn",
  "rose-pine-moon": "Rosé Pine Moon",
  "solarized-dark": "Solarized Dark",
  "solarized-light": "Solarized Light",
  "tokyo-night": "Tokyo Night",
  "tokyo-night-day": "Tokyo Night Day",
  "tokyo-night-storm": "Tokyo Night Storm",
}
const pinned: BuiltinTheme[] = ["darkened", "brightened"]
const cmp = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" })

export const themeLabel = (val: unknown) => {
  const name = themeName(String(val))
  return labels[name as BuiltinTheme] ?? name
}

export function themeNames(all: Record<string, unknown>) {
  const rest = BUILTIN_THEMES.filter((n) => !pinned.includes(n)).toSorted((a, b) => cmp(labels[a], labels[b]))
  const fixed = [...pinned, ...rest].filter((n) => n in all)
  const user = Object.keys(all)
    .filter((n) => !(n in labels))
    .toSorted(cmp)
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
