import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, createSignal } from "solid-js"
import { Keymap } from "../context/keymap"
import { useTheme } from "../context/theme"
import { DialogFrame, DialogHints, useDialog } from "../ui/dialog"

type ImagePreviewItem = Readonly<{
  uri: string
  mention?: Readonly<{ text: string }>
}>

export function DialogImagePreview(props: { images: readonly ImagePreviewItem[]; initial: number }) {
  const dialog = useDialog()
  const dimensions = useTerminalDimensions()
  const theme = useTheme().surface("dialog")
  const [index, setIndex] = createSignal(Math.max(0, Math.min(props.images.length - 1, props.initial)))
  const [failed, setFailed] = createSignal(false)
  const current = createMemo(() => props.images[index()])
  // Reserve the title, two rules, filename, content gap, footer, and bottom padding.
  const imageHeight = createMemo(() => Math.max(1, Math.floor(dimensions().height * 0.6) - 7))

  dialog.setSize("xlarge")

  function move(direction: number) {
    if (props.images.length < 2) return
    setFailed(false)
    setIndex((value) => (value + direction + props.images.length) % props.images.length)
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      { bind: "left", title: "Previous image", group: "Dialog", run: () => move(-1) },
      { bind: "right", title: "Next image", group: "Dialog", run: () => move(1) },
    ],
  }))

  return (
    <DialogFrame
      id="prompt-image-viewer"
      title="image preview"
      gap={1}
      meta={
        <text fg={theme.text.muted}>
          {index() + 1}/{props.images.length}
        </text>
      }
      footer={
        <box flexDirection="row" gap={2}>
          <box onMouseUp={() => move(-1)}>
            <DialogHints hints={props.images.length > 1 ? [["←", "previous"]] : []} />
          </box>
          <box onMouseUp={() => move(1)}>
            <DialogHints hints={props.images.length > 1 ? [["→", "next"]] : []} />
          </box>
          <DialogHints hints={[["esc", "close"]]} />
        </box>
      }
    >
      <image
        id="prompt-image-viewer-image"
        source={current().uri}
        fit="fit"
        protocol="auto"
        width="100%"
        height={imageHeight()}
        onError={() => setFailed(true)}
      />
      <text fg={failed() ? theme.text.feedback.error.base : theme.text.muted} wrapMode="none" truncate>
        {failed() ? "preview unavailable" : (current().mention?.text ?? `image ${index() + 1}`)}
      </text>
    </DialogFrame>
  )
}
