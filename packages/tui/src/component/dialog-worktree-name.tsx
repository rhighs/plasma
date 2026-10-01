import { InputRenderable, RGBA } from "@opentui/core"
import { Slug } from "@supercode/core/util/slug"
import { createSignal, onMount } from "solid-js"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog, type DialogContext } from "../ui/dialog"
import { useConfig } from "../config"
import { mark } from "../logo"

export function DialogWorktreeName(props: { onConfirm: (name: string) => void }) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const shortcuts = Keymap.useShortcuts()
  const config = useConfig().data
  const [inputTarget, setInputTarget] = createSignal<InputRenderable>()
  let input: InputRenderable

  function generate() {
    input.value = Slug.create()
    input.gotoLineEnd()
  }

  function confirm() {
    props.onConfirm(slugify(input.value) || Slug.create())
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    target: inputTarget,
    enabled: inputTarget() !== undefined,
    priority: 1,
    commands: [
      {
        id: "dialog.worktree.generate",
        title: "Generate worktree name",
        group: "Dialog",
        run: generate,
      },
    ],
  }))

  onMount(() => {
    dialog.setSize("medium")
    setTimeout(() => {
      if (!input || input.isDestroyed) return
      input.focus()
    }, 1)
  })

  return (
    <DialogFrame
      title="name worktree"
      footer={
        <DialogHints
          hints={[
            ["enter", "create"],
            [shortcuts.get("dialog.worktree.generate") ?? "tab", "generate"],
            ["esc", "close"],
          ]}
        />
      }
    >
      <box flexDirection="row" gap={1}>
        <text fg={theme.text.formfield.selected} flexShrink={0}>
          {mark}
        </text>
        <input
          flexGrow={1}
          backgroundColor={RGBA.fromInts(0, 0, 0, 0)}
          focusedBackgroundColor={RGBA.fromInts(0, 0, 0, 0)}
          cursorStyle={config.cursor}
          ref={(value: InputRenderable) => {
            input = value
            setInputTarget(value)
          }}
          onSubmit={confirm}
          placeholder="worktree name"
          placeholderColor={theme.text.muted}
          textColor={theme.text.formfield.base}
          focusedTextColor={theme.text.formfield.base}
          cursorColor={theme.text.formfield.selected}
        />
      </box>
    </DialogFrame>
  )
}

DialogWorktreeName.show = (dialog: DialogContext) =>
  new Promise<string | null>((resolve) => {
    dialog.replace(
      () => <DialogWorktreeName onConfirm={resolve} />,
      () => resolve(null),
    )
  })

function slugify(input: string) {
  return input
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .replace(/-+$/, "")
}
