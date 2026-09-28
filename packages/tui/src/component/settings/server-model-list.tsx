import { TextAttributes } from "@opentui/core"
import { createMemo, createSignal, For, onMount, Show } from "solid-js"
import { useData } from "../../context/data"
import { Keymap } from "../../context/keymap"
import { useTheme } from "../../context/theme"
import type { ScreenProps } from "./registry"
import { Row } from "./rows"

export function modelRef(val: unknown) {
  if (typeof val === "string") return val
  if (!val || typeof val !== "object") return undefined
  const sel = val as { providerID?: string; model?: string; variant?: string }
  if (!sel.providerID || !sel.model) return undefined
  return `${sel.providerID}/${sel.model}${sel.variant ? `#${sel.variant}` : ""}`
}

export function ModelList(props: ScreenProps) {
  const data = useData()
  const theme = useTheme()
  const cur = () => modelRef(props.setting.read(props.ctx))
  const opts = createMemo(() => [
    { ref: null, label: "unset" },
    ...(data.location.model.list() ?? [])
      .filter((m) => m.status !== "deprecated")
      .map((m) => ({ ref: `${m.providerID}/${m.id}`, label: `${m.providerID}/${m.id}` }))
      .toSorted((a, b) => a.ref.localeCompare(b.ref)),
  ])
  const [sel, setSel] = createSignal(0)
  const [pending, setPending] = createSignal(false)
  const [err, setErr] = createSignal<string>()
  const width = () => Math.max(8, ...opts().map((o) => o.label.length))

  onMount(() => {
    data.location.model.invalidate()
    void data.location.model.sync().then(() =>
      setSel(
        Math.max(
          0,
          opts().findIndex((o) => o.ref === (cur() ?? null)),
        ),
      ),
    )
    props.back(() => {
      props.close()
      return true
    })
  })

  async function pick() {
    const opt = opts()[sel()]
    if (!opt || pending() || !props.setting.write) return
    if (opt.ref === (cur() ?? null)) return props.close()
    setPending(true)
    setErr(undefined)
    await props.setting
      .write(props.ctx, opt.ref)
      .then(() => props.close())
      .catch((e: unknown) => setErr(e instanceof Error ? e.message : String(e)))
      .finally(() => setPending(false))
  }

  function move(dir: number) {
    const n = opts().length
    setSel((sel() + dir + n) % n)
  }

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous model", group: "Settings", run: () => move(-1) },
      { bind: "down", title: "Next model", group: "Settings", run: () => move(1) },
      { bind: "return", title: "Choose model", group: "Settings", run: () => void pick() },
    ],
  }))

  return (
    <box flexGrow={1} minHeight={0}>
      <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
        {props.setting.label}
      </text>
      <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
        <For each={opts()}>
          {(o, i) => (
            <Row
              label={o.label}
              width={width()}
              value={o.ref === (cur() ?? null) ? "●" : ""}
              active={i() === sel()}
              pending={pending() && i() === sel()}
              error={i() === sel() ? err() : undefined}
              onMouseUp={() => setSel(i())}
            />
          )}
        </For>
      </scrollbox>
      <Show when={(data.location.model.list() ?? []).length === 0}>
        <text fg={theme.text.muted}>No models available. Connect a provider first.</text>
      </Show>
      <text fg={theme.text.muted} wrapMode="none">
        {"enter choose · ↑↓ move · esc back"}
      </text>
    </box>
  )
}
