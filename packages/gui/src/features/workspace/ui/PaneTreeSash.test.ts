// @vitest-environment happy-dom
import { act, createElement, type ComponentProps } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { EditorPane, LayoutNode } from "../model/layout"
import { PaneTree } from "./PaneTree"

vi.mock("../../files/ui/FilePane", async () => {
  const { createElement } = await import("react")
  return {
    FilePane: ({
      pane,
      onPaneDragStart,
    }: {
      pane: EditorPane
      onPaneDragStart?: ComponentProps<"button">["onPointerDown"]
    }) => createElement("button", { "data-drag-pane": pane.id, onPointerDown: onPaneDragStart }, pane.id),
  }
})

vi.mock("../../sessions/ui/SessionPane", () => ({ SessionPane: () => null }))

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("pane sash keyboard", () => {
  const layout: LayoutNode = {
    type: "split",
    id: "split",
    dir: "right",
    children: [
      { type: "leaf", id: "first-pane" },
      { type: "leaf", id: "second-pane" },
    ],
    sizes: [0.5, 0.5],
  }
  const editorPanes: EditorPane[] = [
    { id: "first-pane", files: [], activeFileId: "" },
    { id: "second-pane", files: [], activeFileId: "" },
  ]

  it("adjusts and resets the split ratio from the keyboard", () => {
    const onRatio = vi.fn()
    const noop = vi.fn()
    const props: ComponentProps<typeof PaneTree> = {
      visible: true,
      layout,
      sessions: [],
      editorPanes,
      dirtyFileIds: new Set(),
      fileErrorCounts: new Map(),
      focusedId: "first-pane",
      composerFocused: false,
      recents: [],
      onFocus: noop,
      onClose: noop,
      onSelectFile: noop,
      onCloseFile: noop,
      onCloseOtherFiles: noop,
      onReorderFiles: noop,
      onFileDirtyChange: noop,
      onFileErrorCountChange: noop,
      onRatio,
      onCwdChange: noop,
      onBranchChange: noop,
      onModelChange: noop,
      onModelSettingsChange: noop,
      onRuntimeModeChange: noop,
      onSubmit: noop,
      onStop: noop,
      onCompactContext: noop,
      onPlaceSessionInFolder: noop,
      onDeleteQueuedMessage: noop,
      onEditQueuedMessage: noop,
      onQueuedMessageEditingChange: noop,
      onSteerQueuedMessage: noop,
      onResumeQueue: noop,
      onApproval: noop,
      onQuestionReply: noop,
      onOpenFile: noop,
      onOpenDiff: noop,
      onOpenPlan: noop,
      onUpdatePlan: noop,
      onBuildPlan: noop,
      onMovePane: noop,
      onDetachPane: noop,
      onNewTerminal: noop,
    }
    act(() => root.render(createElement(PaneTree, props)))
    const sash = container.querySelector<HTMLElement>('[role="separator"]')!
    expect(sash.tabIndex).toBe(0)
    const key = (k: string, shiftKey = false) =>
      act(() => {
        sash.dispatchEvent(new KeyboardEvent("keydown", { key: k, shiftKey, bubbles: true, cancelable: true }))
      })
    key("ArrowRight")
    expect(onRatio).toHaveBeenLastCalledWith("split", 0, 0.52)
    key("ArrowLeft", true)
    expect(onRatio).toHaveBeenLastCalledWith("split", 0, 0.4)
    key("Home")
    expect(onRatio).toHaveBeenLastCalledWith("split", 0, 0.5)
  })
})
