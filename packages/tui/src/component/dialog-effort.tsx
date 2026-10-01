import { createMemo, createSignal, For, Show } from "solid-js"
import { useClient } from "../context/client"
import { useData } from "../context/data"
import { Keymap } from "../context/keymap"
import { useLocal } from "../context/local"
import { useRoute } from "../context/route"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog } from "../ui/dialog"
import { useToast } from "../ui/toast"

type Level = {
  id: string
  label: string
  description: string
}

const AUTO_LEVEL: Level = {
  id: "default",
  label: "auto",
  description: "Use the default effort level for your model",
}

// Claude Code's effort levels. Variant ids outside this set are model specific.
const DESCRIPTIONS: Record<string, string> = {
  low: "Quick, straightforward implementation",
  medium: "Balanced approach with standard testing",
  high: "Comprehensive implementation with extensive testing",
  xhigh: "Extended reasoning with thorough analysis (on supported models)",
  max: "Maximum capability with deepest reasoning (on supported models)",
}

const NEUTRAL_DESCRIPTION = "Model variant for this session"

function level(id: string): Level {
  if (id === "default") return AUTO_LEVEL
  return { id, label: id, description: DESCRIPTIONS[id] ?? NEUTRAL_DESCRIPTION }
}

export function DialogEffort() {
  const local = useLocal()
  const dialog = useDialog()
  const toast = useToast()
  const theme = useTheme().surface("dialog")
  const route = useRoute()
  const data = useData()
  const client = useClient()

  dialog.setSize("large")

  const sessionID = createMemo(() => (route.data.type === "session" ? route.data.sessionID : undefined))
  const session = createMemo(() => {
    const id = sessionID()
    return id ? data.session.get(id) : undefined
  })

  const levels = createMemo(() => [
    AUTO_LEVEL,
    ...local.model.variant
      .list()
      .filter((variant) => variant !== "default")
      .map(level),
  ])

  // Captured when the picker opens so an untouched confirm never writes.
  const openedVariant = local.model.variant.current()
  const openedUltracode = session()?.metadata?.ultracode === true

  const [index, setIndex] = createSignal(
    Math.max(
      0,
      levels().findIndex((item) => item.id === (openedVariant ?? "default")),
    ),
  )
  const [ultracode, setUltracode] = createSignal(openedUltracode)

  const selected = () => levels()[index()]

  const move = (direction: 1 | -1) => {
    setIndex((current) => Math.min(levels().length - 1, Math.max(0, current + direction)))
  }

  const confirm = () => {
    const next = selected()
    const id = sessionID()
    const levelChanged = next.id !== (openedVariant ?? "default")
    const ultracodeChanged = id !== undefined && ultracode() !== openedUltracode
    if (levelChanged) local.model.variant.set(next.id === "default" ? undefined : next.id)
    if (ultracodeChanged && id) {
      void client.api.session
        .update({ sessionID: id, metadata: { ...(session()?.metadata ?? {}), ultracode: ultracode() } })
        .catch(toast.error)
    }
    dialog.clear()
    const effort = { message: `Set effort level to ${next.label} (this session only)`, variant: "info" as const }
    if (!ultracodeChanged) {
      toast.show(effort)
      return
    }
    if (levelChanged) toast.show(effort)
    toast.show({
      message: ultracode()
        ? `Ultracode on (this session only): dynamic workflows on every task. Effort stays ${next.label}.`
        : `Ultracode off. Effort stays ${next.label}.`,
      variant: "info",
    })
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      { bind: "left", title: "Faster", group: "Dialog", run: () => move(-1) },
      { bind: "h", title: "Faster", group: "Dialog", run: () => move(-1) },
      { bind: "right", title: "Smarter", group: "Dialog", run: () => move(1) },
      { bind: "l", title: "Smarter", group: "Dialog", run: () => move(1) },
      {
        bind: "u",
        title: "Toggle ultracode",
        group: "Dialog",
        enabled: () => sessionID() !== undefined,
        run: () => {
          setUltracode((value) => !value)
        },
      },
      { bind: "return", title: "Set effort level", group: "Dialog", run: confirm },
    ],
  }))

  const track = createMemo(() => {
    const parts: { text: string; selected: boolean }[] = [{ text: "Faster", selected: false }]
    let offset = "Faster".length
    let marker = 0
    levels().forEach((item, itemIndex) => {
      parts.push({ text: " ── ", selected: false })
      offset += 4
      const current = itemIndex === index()
      if (current) marker = offset + Math.floor(item.label.length / 2)
      parts.push({ text: item.label, selected: current })
      offset += item.label.length
    })
    parts.push({ text: " ── ", selected: false })
    parts.push({ text: "Smarter", selected: false })
    return { parts, marker }
  })

  const hints = createMemo<[string, string][]>(() => [
    ["←/→", "effort"],
    ...(sessionID() ? ([["u", "ultracode"]] as [string, string][]) : []),
    ["enter", "set"],
    ["esc", "close"],
  ])

  return (
    <DialogFrame title="Effort" gap={1} footer={<DialogHints hints={hints()} />}>
      <box flexDirection="column">
        <text wrapMode="none" truncate>
          <For each={track().parts}>
            {(part) =>
              part.selected ? (
                <b style={{ fg: theme.text.action.primary.focused }}>{part.text}</b>
              ) : (
                <span style={{ fg: theme.text.muted }}>{part.text}</span>
              )
            }
          </For>
        </text>
        <text wrapMode="none" fg={theme.text.action.primary.focused}>
          {" ".repeat(track().marker)}▲
        </text>
      </box>
      <text fg={theme.text.base} wrapMode="word">
        {selected().description}
      </text>
      <Show when={sessionID()}>
        <box flexDirection="column">
          <box flexDirection="row" justifyContent="space-between" gap={1}>
            <text fg={theme.text.base} wrapMode="none" truncate>
              Ultracode (any effort level, this session only)
            </text>
            <text fg={ultracode() ? theme.text.feedback.success.base : theme.text.muted}>
              {ultracode() ? "on" : "off"}
            </text>
          </box>
          <text fg={theme.text.muted} wrapMode="none" truncate>
            dynamic workflows on every task
          </text>
        </box>
      </Show>
    </DialogFrame>
  )
}
