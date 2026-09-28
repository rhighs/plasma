import { CliRenderEvents, TextAttributes, type ScrollBoxRenderable } from "@opentui/core"
import { stringifyKeyStroke, type KeyLike } from "@opentui/keymap"
import { useRenderer } from "@opentui/solid"
import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js"
import { useConfig } from "../../config"
import { TuiKeybind } from "../../config/keybind"
import { Keymap } from "../../context/keymap"
import { useTheme } from "../../context/theme"
import { useToast } from "../../ui/toast"
import type { SearchEntry, TabProps } from "./registry"
import { Row } from "./rows"

type Name = keyof typeof TuiKeybind.Definitions

const PREFIX = "keybinds."

const names = (Object.keys(TuiKeybind.Definitions) as Name[]).filter(
  (n) => !TuiKeybind.Definitions[n].description.startsWith("Deprecated"),
)

const groupOf = (name: string) => {
  const head = name.split(".")[0]
  return head[0].toUpperCase() + head.slice(1)
}

const groups = [...new Set(names.map(groupOf))]

const width = Math.min(32, Math.max(...names.map((n) => n.length)))

export const search: readonly SearchEntry[] = names.map((name) => ({
  id: PREFIX + name,
  tab: "keys",
  group: groupOf(name),
  label: name,
  description: TuiKeybind.Definitions[name].description,
}))

export function strokes(val: TuiKeybind.BindingValueSchema | KeyLike | undefined): string[] {
  if (val === undefined || val === false || val === "none") return []
  if (typeof val === "string")
    return val
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean)
  if ("key" in val) return strokes(val.key)
  if ("name" in val) return [stringifyKeyStroke(val)]
  return val.flatMap(strokes)
}

export function KeysTab(props: TabProps) {
  const config = useConfig()
  const theme = useTheme()
  const toast = useToast()
  const keymap = Keymap.use()
  const renderer = useRenderer()
  const start = props.focus?.startsWith(PREFIX) ? names.indexOf(props.focus.slice(PREFIX.length) as Name) : -1
  const [idx, setIdx] = createSignal(Math.max(0, start))
  const [capturing, setCapturing] = createSignal<Name>()
  let scroll: ScrollBoxRenderable | undefined

  const current = (name: Name) => config.data.keybinds.get(name).flatMap((b) => strokes(b.key))
  const changed = (name: Name) => current(name).join(",") !== strokes(TuiKeybind.Definitions[name].default).join(",")
  const owners = createMemo(() => {
    const map = new Map<string, Name[]>()
    for (const name of names) for (const key of current(name)) map.set(key, [...(map.get(key) ?? []), name])
    return map
  })
  const clash = (name: Name) => {
    if (!changed(name)) return undefined
    const others = [...new Set(current(name).flatMap((key) => owners().get(key) ?? []))].filter((n) => n !== name)
    return others.length ? `also bound to ${others.join(", ")}` : undefined
  }
  const selected = () => names[idx()]

  function select(i: number) {
    setIdx(i)
    scroll?.scrollChildIntoView(`key-${names[i]}`)
  }

  function move(dir: number) {
    select((idx() + dir + names.length) % names.length)
  }

  function groupJump(dir: number) {
    const next = groups[(groups.indexOf(groupOf(selected())) + dir + groups.length) % groups.length]
    select(names.findIndex((n) => groupOf(n) === next))
  }

  function write(name: Name, val: string | undefined) {
    return config
      .update((draft: Record<string, unknown>) => {
        const binds: Record<string, unknown> = { ...(draft.keybinds as Record<string, unknown> | undefined) }
        if (val === undefined) delete binds[name]
        else binds[name] = val
        if (Object.keys(binds).length) draft.keybinds = binds
        else delete draft.keybinds
      })
      .catch(toast.error)
  }

  function stop() {
    setCapturing(undefined)
    props.capture(false)
  }

  onMount(() => {
    if (start <= 0) return
    const reveal = () => select(start)
    renderer.once(CliRenderEvents.FRAME, reveal)
    renderer.requestRender()
    onCleanup(() => renderer.off(CliRenderEvents.FRAME, reveal))
  })

  onCleanup(
    keymap.intercept(
      "key",
      ({ event, consume }) => {
        const name = capturing()
        if (!name) return
        consume()
        stop()
        if (event.name === "escape") return
        void write(
          name,
          stringifyKeyStroke({
            name: event.name,
            ctrl: event.ctrl,
            shift: event.shift,
            meta: event.meta,
            super: event.super,
            hyper: event.hyper,
          }),
        )
      },
      { priority: 100 },
    ),
  )

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous binding", group: "Settings", run: () => move(-1) },
      { bind: "down", title: "Next binding", group: "Settings", run: () => move(1) },
      { bind: "tab", title: "Next section", group: "Settings", run: () => groupJump(1) },
      { bind: "shift+tab", title: "Previous section", group: "Settings", run: () => groupJump(-1) },
      {
        bind: "return",
        title: "Rebind",
        group: "Settings",
        run: () => {
          setCapturing(selected())
          props.capture(true)
        },
      },
      {
        bind: "backspace",
        title: "Reset binding",
        group: "Settings",
        run: () => void write(selected(), undefined),
      },
    ],
  }))

  return (
    <box flexGrow={1} minHeight={0}>
      <scrollbox
        flexGrow={1}
        minHeight={0}
        scrollbarOptions={{ visible: false }}
        ref={(r: ScrollBoxRenderable) => (scroll = r)}
      >
        <For each={names}>
          {(name, i) => (
            <box id={`key-${name}`} flexShrink={0}>
              <Show when={i() === 0 || groupOf(names[i() - 1]) !== groupOf(name)}>
                <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
                  {groupOf(name)}
                </text>
              </Show>
              <Row
                label={name}
                width={width}
                value={capturing() === name ? "press a key…" : current(name).join(", ") || "none"}
                active={i() === idx()}
                changed={changed(name)}
                badge={clash(name)}
                onMouseUp={() => select(i())}
              />
            </box>
          )}
        </For>
      </scrollbox>
      <box flexShrink={0} paddingTop={1}>
        <text fg={theme.text.muted} wrapMode="word">
          {capturing()
            ? "Press the new key. Esc cancels."
            : `${TuiKeybind.Definitions[selected()].description}. Enter rebinds; Backspace resets to the default.`}
        </text>
      </box>
    </box>
  )
}
