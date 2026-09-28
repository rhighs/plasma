import { InputRenderable, ScrollBoxRenderable, TextAttributes } from "@opentui/core"
import { isConfigGlobalInvalidError, type ConfigUpdateInput, type JsonValue } from "@supercode/client"
import { createMemo, createSignal, For, onMount, Show } from "solid-js"
import { useConfig } from "../../config"
import { useClient } from "../../context/client"
import { useData } from "../../context/data"
import { Keymap } from "../../context/keymap"
import { useTheme } from "../../context/theme"
import { Row } from "./rows"

export type Item = {
  readonly key: string
  readonly label: string
  readonly value: string
  readonly group?: string
  readonly description?: string
  readonly badge?: string
  readonly error?: string
  readonly pending?: boolean
  readonly edit?: string
  readonly submit?: (text: string) => void
  readonly run?: () => void
}

export function Menu(props: {
  readonly items: readonly Item[]
  readonly title?: string
  readonly sel?: string
  readonly capture: (on: boolean) => void
  readonly back: (fn: (() => boolean) | undefined) => void
  readonly onBack?: () => boolean
}) {
  const theme = useTheme()
  const cfg = useConfig()
  const [sel, setSel] = createSignal<string | undefined>(props.sel)
  const [edit, setEdit] = createSignal<{ key: string; text: string }>()
  let scroll: ScrollBoxRenderable | undefined
  const items = createMemo(() => props.items)

  const idx = () =>
    Math.max(
      0,
      items().findIndex((i) => i.key === sel()),
    )
  const cur = () => items()[idx()]
  const width = () => Math.min(32, Math.max(8, ...items().map((i) => i.label.length)))

  function move(dir: number) {
    const n = items().length
    if (!n) return
    setSel(items()[(idx() + dir + n) % n].key)
    reveal()
  }

  function reveal() {
    if (!scroll) return
    const target = scroll.getChildren()[idx()]
    if (!target) return
    const y = target.y - scroll.y
    if (y >= scroll.height) scroll.scrollBy(y - scroll.height + 1)
    if (y < 0) scroll.scrollBy(y)
  }

  function activate() {
    const item = cur()
    if (!item) return
    if (item.edit !== undefined && item.submit) {
      setEdit({ key: item.key, text: item.edit })
      props.capture(true)
      return
    }
    item.run?.()
  }

  function stop() {
    setEdit(undefined)
    props.capture(false)
  }

  function submit() {
    const e = edit()
    const item = items().find((i) => i.key === e?.key)
    stop()
    if (e && item?.submit) item.submit(e.text)
  }

  onMount(() =>
    props.back(() => {
      if (edit()) {
        stop()
        return true
      }
      return props.onBack?.() ?? false
    }),
  )

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous", group: "Settings", enabled: () => !edit(), run: () => move(-1) },
      { bind: "down", title: "Next", group: "Settings", enabled: () => !edit(), run: () => move(1) },
      { bind: "return", title: "Open", group: "Settings", enabled: () => !edit(), run: activate },
    ],
  }))

  return (
    <box flexGrow={1} minHeight={0}>
      <Show when={props.title}>
        <text flexShrink={0} fg={theme.text.base} attributes={TextAttributes.BOLD}>
          {props.title}
        </text>
      </Show>
      <scrollbox
        flexGrow={1}
        minHeight={0}
        scrollbarOptions={{ visible: false }}
        ref={(r: ScrollBoxRenderable) => (scroll = r)}
      >
        <For each={items()}>
          {(item, i) => (
            <box flexShrink={0}>
              <Show when={item.group && item.group !== items()[i() - 1]?.group}>
                <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
                  {item.group}
                </text>
              </Show>
              <Row
                label={item.label}
                width={width()}
                value={item.value}
                active={item.key === cur()?.key}
                pending={item.pending}
                badge={item.badge}
                error={item.error}
                onMouseUp={() => setSel(item.key)}
                edit={
                  edit()?.key === item.key ? (
                    <input
                      flexGrow={1}
                      value={edit()?.text}
                      textColor={theme.text.formfield.base}
                      focusedTextColor={theme.text.formfield.focused}
                      focusedBackgroundColor={theme.background.formfield.focused}
                      cursorColor={theme.text.formfield.focused}
                      cursorStyle={cfg.data.cursor}
                      onInput={(v) => setEdit((e) => (e ? { ...e, text: v } : e))}
                      onSubmit={submit}
                      ref={(r: InputRenderable) => setTimeout(() => !r.isDestroyed && r.focus(), 1)}
                    />
                  ) : undefined
                }
              />
            </box>
          )}
        </For>
      </scrollbox>
      <Show when={cur()?.description}>
        {(desc) => (
          <box flexShrink={0} paddingTop={1}>
            <text fg={theme.text.muted} wrapMode="word">
              {desc()}
            </text>
          </box>
        )}
      </Show>
    </box>
  )
}

export function useGlobal() {
  const client = useClient()
  const data = useData()
  const [global, setGlobal] = createSignal<{ readonly [key: string]: JsonValue }>({})
  const [banner, setBanner] = createSignal<string>()

  function refresh() {
    data.location.config.invalidate()
    data.location.mcp.server.invalidate()
    return Promise.all([
      client.api.config.global().then(setGlobal),
      data.location.config.sync(),
      data.location.mcp.server.sync(),
    ]).catch((err: unknown) => setBanner(message(err)))
  }

  async function write(patch: Record<string, unknown>) {
    await client.api.config.update(patch as ConfigUpdateInput)
    await refresh()
  }

  onMount(() => void refresh())

  return {
    global,
    banner,
    write,
    refresh,
    get entries() {
      return data.location.config.list() ?? []
    },
  }
}

export function message(err: unknown) {
  if (isConfigGlobalInvalidError(err)) return `Global config is invalid (${err.file}): ${err.message}`
  return err instanceof Error ? err.message : String(err)
}

export function words(text: string): string[] {
  return (text.match(/(?:[^\s"]+|"[^"]*")+/g) ?? []).map((w) => w.replaceAll('"', ""))
}

export function quote(list: readonly string[]) {
  return list.map((w) => (/\s/.test(w) || w === "" ? `"${w}"` : w)).join(" ")
}

export function pairs(text: string): Record<string, string> | string {
  const out: Record<string, string> = {}
  for (const w of words(text)) {
    const at = w.indexOf("=")
    if (at <= 0) return "Enter KEY=VALUE pairs separated by spaces"
    out[w.slice(0, at)] = w.slice(at + 1)
  }
  return out
}

export function unpairs(rec: Readonly<Record<string, string>> | undefined) {
  return quote(Object.entries(rec ?? {}).map(([k, v]) => `${k}=${v}`))
}

export function mask(rec: Readonly<Record<string, string>> | undefined) {
  const keys = Object.keys(rec ?? {})
  return keys.length ? keys.map((k) => `${k}=•••`).join(" ") : "none"
}
