import { InputRenderable, TextAttributes } from "@opentui/core"
import { createSignal, For, onMount, Show } from "solid-js"
import { useConfig } from "../../config"
import { Keymap } from "../../context/keymap"
import { useTheme } from "../../context/theme"
import type { ScreenProps } from "./registry"
import { Row } from "./rows"

export function ListEditor(props: ScreenProps) {
  const config = useConfig()
  const theme = useTheme()
  const init = props.setting.read(props.ctx)
  const [items, setItems] = createSignal<readonly string[]>(Array.isArray(init) ? init.map(String) : [])
  const [sel, setSel] = createSignal(0)
  const [edit, setEdit] = createSignal<number>()
  let text = ""
  const [pending, setPending] = createSignal(false)
  const [err, setErr] = createSignal<string>()
  const width = () => Math.min(48, Math.max(12, ...items().map((x) => x.length)))
  const idle = () => edit() === undefined && !pending()

  onMount(() =>
    props.back(() => {
      if (edit() !== undefined) {
        setEdit(undefined)
        return true
      }
      props.close()
      return true
    }),
  )

  async function save(next: readonly string[], idx: number) {
    if (!props.setting.write) return
    const prev = items()
    setItems(next)
    setSel(Math.max(0, Math.min(idx, next.length)))
    setPending(true)
    setErr(undefined)
    await props.setting
      .write(props.ctx, [...next])
      .catch((e: unknown) => {
        setItems(prev)
        setErr(e instanceof Error ? e.message : String(e))
      })
      .finally(() => setPending(false))
  }

  function submit() {
    const idx = edit()
    const val = text.trim()
    setEdit(undefined)
    if (idx === undefined || !val) return
    const list = items()
    if (idx >= list.length) return void save([...list, val], list.length)
    if (list[idx] === val) return
    void save(list.with(idx, val), idx)
  }

  function open() {
    text = items()[sel()] ?? ""
    setEdit(sel())
  }

  function add() {
    text = ""
    setSel(items().length)
    setEdit(items().length)
  }

  function remove() {
    const list = items()
    const idx = sel()
    if (idx >= list.length) return
    void save(
      list.filter((_, i) => i !== idx),
      Math.min(idx, list.length - 2),
    )
  }

  function shift(dir: number) {
    const list = items()
    const idx = sel()
    const dst = idx + dir
    if (idx >= list.length || dst < 0 || dst >= list.length) return
    void save(list.with(idx, list[dst]).with(dst, list[idx]), dst)
  }

  function move(dir: number) {
    const n = items().length + 1
    setSel((sel() + dir + n) % n)
  }

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous command", group: "Settings", enabled: idle, run: () => move(-1) },
      { bind: "down", title: "Next command", group: "Settings", enabled: idle, run: () => move(1) },
      { bind: "shift+up", title: "Move command up", group: "Settings", enabled: idle, run: () => shift(-1) },
      { bind: "shift+down", title: "Move command down", group: "Settings", enabled: idle, run: () => shift(1) },
      { bind: "return", title: "Edit command", group: "Settings", enabled: idle, run: open },
      { bind: "a", title: "Add command", group: "Settings", enabled: idle, run: add },
      { bind: "d", title: "Remove command", group: "Settings", enabled: idle, run: remove },
    ],
  }))

  const field = (idx: number) => {
    if (edit() !== idx) return undefined
    return (
      <input
        flexGrow={1}
        value={text}
        textColor={theme.text.formfield.base}
        focusedTextColor={theme.text.formfield.focused}
        focusedBackgroundColor={theme.background.formfield.focused}
        cursorColor={theme.text.formfield.focused}
        cursorStyle={config.data.cursor}
        onInput={(v) => (text = v)}
        onSubmit={submit}
        ref={(r: InputRenderable) => setTimeout(() => !r.isDestroyed && r.focus(), 1)}
      />
    )
  }

  return (
    <box flexGrow={1} minHeight={0}>
      <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
        {props.setting.label}
      </text>
      <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
        <For each={items()}>
          {(x, i) => (
            <Row
              label={edit() === i() ? `${i() + 1}.` : `${i() + 1}. ${x}`}
              width={width() + 4}
              value=""
              active={i() === sel()}
              pending={pending() && i() === sel()}
              edit={field(i())}
              onMouseUp={() => setSel(i())}
            />
          )}
        </For>
        <Row
          label="+ Add command"
          width={width() + 4}
          value=""
          active={sel() === items().length}
          edit={field(items().length)}
          onMouseUp={() => setSel(items().length)}
        />
      </scrollbox>
      <Show when={err()}>
        {(msg) => (
          <text fg={theme.text.feedback.error.base} wrapMode="word">
            {msg()}
          </text>
        )}
      </Show>
      <text fg={theme.text.muted} wrapMode="none">
        {edit() !== undefined
          ? "enter save · empty cancels · esc cancel"
          : "enter edit · a add · d remove · shift+↑↓ reorder · esc back"}
      </text>
    </box>
  )
}
