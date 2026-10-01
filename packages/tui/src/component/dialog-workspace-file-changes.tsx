import { useKeyboard, useTerminalDimensions } from "@opentui/solid"
import type { VcsFileStatus } from "@supercode/client"
import { createMemo, For } from "solid-js"
import { createStore } from "solid-js/store"
import { FilePath } from "../ui/file-path"
import { useTheme } from "../context/theme"
import { useConfig } from "../config"
import { DialogFrame, DialogHints, useDialog, type DialogContext } from "../ui/dialog"
import { getScrollAcceleration } from "../util/scroll"
import { sheetGutter } from "../ui/layout"

const options = ["no", "yes"] as const

export type WorkspaceFileChangesChoice = (typeof options)[number]

function statusLabel(status: VcsFileStatus["status"]) {
  if (status === "added") return "A"
  if (status === "deleted") return "D"
  return "M"
}

function changeCountWidth(file: VcsFileStatus) {
  // The "plus 2" is for spaces
  return `${file.additions ? `+${file.additions}` : ""}${file.deletions ? ` -${file.deletions}` : ""}`.length + 2
}

export function DialogWorkspaceFileChanges(props: {
  files: VcsFileStatus[]
  onSelect: (choice: WorkspaceFileChangesChoice) => void
  title?: string
  message?: string
}) {
  const dialog = useDialog()
  const theme = useTheme().surface("dialog")
  const overlayTheme = useTheme()
  const config = useConfig().data
  const dimensions = useTerminalDimensions()
  const scrollAcceleration = createMemo(() => getScrollAcceleration(config))
  const [store, setStore] = createStore({ active: "yes" as WorkspaceFileChangesChoice })
  const height = createMemo(() => Math.min(props.files.length, 8))
  const fileNameWidth = createMemo(() =>
    Math.max(
      2,
      Math.min(60, dimensions().width - sheetGutter(dimensions().width) * 2) -
        6 -
        Math.max(7, ...props.files.map(changeCountWidth)),
    ),
  )

  function confirm() {
    props.onSelect(store.active)
    dialog.clear()
  }

  useKeyboard((evt) => {
    if (evt.name === "return") {
      evt.preventDefault()
      evt.stopPropagation()
      confirm()
      return
    }
    if (evt.name === "left") {
      evt.preventDefault()
      evt.stopPropagation()
      const index = options.indexOf(store.active)
      setStore("active", options[Math.max(index - 1, 0)])
      return
    }
    if (evt.name === "right") {
      evt.preventDefault()
      evt.stopPropagation()
      const index = options.indexOf(store.active)
      setStore("active", options[Math.min(index + 1, options.length - 1)])
    }
  })

  return (
    <DialogFrame
      title={props.title ?? "worktree changes"}
      gap={1}
      footer={
        <DialogHints
          hints={[
            ["←→", "choose"],
            ["enter", "select"],
            ["esc", "close"],
          ]}
        />
      }
    >
      <text fg={theme.text.muted} wrapMode="word">
        {props.message ?? "move these changes with the session?"}
      </text>
      <scrollbox height={height()} scrollbarOptions={{ visible: false }} scrollAcceleration={scrollAcceleration()}>
        <For each={props.files}>
          {(item) => (
            <box flexDirection="row" justifyContent="space-between">
              <box flexDirection="row" minWidth={0} flexShrink={1}>
                <box width={2} flexShrink={0}>
                  <text fg={overlayTheme.text.muted}>{statusLabel(item.status)}</text>
                </box>
                <FilePath value={item.file} maxWidth={fileNameWidth()} fg={overlayTheme.text.muted} />
              </box>
              <box flexDirection="row" gap={1} minWidth={7} flexShrink={0} justifyContent="flex-end">
                <text>
                  {" "}
                  {item.additions ? <span style={{ fg: overlayTheme.diff.text.added }}>+{item.additions}</span> : null}
                  {item.deletions ? (
                    <span style={{ fg: overlayTheme.diff.text.removed }}> -{item.deletions}</span>
                  ) : null}
                </text>
              </box>
            </box>
          )}
        </For>
      </scrollbox>
      <box flexDirection="row" gap={1}>
        <For each={options}>
          {(item) => (
            <box
              paddingLeft={1}
              paddingRight={1}
              backgroundColor={item === store.active ? theme.background.action.primary.focused : undefined}
              onMouseMove={() => setStore("active", item)}
              onMouseUp={() => {
                setStore("active", item)
                props.onSelect(item)
                dialog.clear()
              }}
            >
              <text fg={item === store.active ? theme.text.action.primary.focused : theme.text.muted}>
                {item === "yes" ? "move changes" : "leave changes"}
              </text>
            </box>
          )}
        </For>
      </box>
    </DialogFrame>
  )
}

DialogWorkspaceFileChanges.show = (
  dialog: DialogContext,
  files: VcsFileStatus[],
  options?: { title?: string; message?: string },
) => {
  return new Promise<WorkspaceFileChangesChoice | undefined>((resolve) => {
    dialog.replace(
      () => <DialogWorkspaceFileChanges files={files} onSelect={resolve} {...options} />,
      () => resolve(undefined),
    )
  })
}
