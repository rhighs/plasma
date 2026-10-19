// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { SessionPane, type SessionPaneProps } from "./SessionPane"

const probes = vi.hoisted(() => ({ composer: vi.fn(), runs: [] }))

vi.mock("./Composer", () => ({
  Composer: (props: unknown) => {
    probes.composer(props)
    return null
  },
}))

vi.mock("../../orchestration/model/orchestration", async (original) => ({
  ...(await original<typeof import("../../orchestration/model/orchestration")>()),
  orchestrator: {
    subscribe: () => () => {},
    snapshot: () => probes.runs,
    hydrate: async () => {},
  },
}))

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  probes.composer.mockClear()
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.stubGlobal(
    "requestAnimationFrame",
    vi.fn(() => 1),
  )
  vi.stubGlobal("cancelAnimationFrame", vi.fn())
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const noop = () => {}
const file = { id: "file", name: "notes.txt", mimeType: "text/plain", kind: "file" as const, size: 1 }

function props(): SessionPaneProps {
  return {
    session: {
      id: "chat",
      title: "Chat",
      cwd: "/repo",
      harness: "claude",
      model: "",
      modelSettings: {},
      runtimeMode: "supervised",
      blocks: [{ id: "user", role: "user", text: "Hello" }],
      queuedMessages: [{ id: "a", text: "first", attachments: [file] }],
      sendingQueuedMessageId: "a",
    },
    visible: true,
    focused: true,
    inSplit: false,
    composerFocused: false,
    onApproval: noop,
    onQuestionReply: noop,
    onOpenFile: noop,
    onOpenDiff: noop,
    onOpenPlan: noop,
    onBuildPlan: noop,
    onNewTerminal: noop,
  } as SessionPaneProps
}

const composerProps = () => probes.composer.mock.lastCall![0]

it("binds queue edits and moves to the session", () => {
  const pane = props()
  pane.onEditQueuedMessage = vi.fn()
  pane.onMoveQueuedMessage = vi.fn()
  act(() => root.render(createElement(SessionPane, pane)))
  composerProps().onEditQueuedMessage("a", "edited", [])
  expect(pane.onEditQueuedMessage).toHaveBeenCalledWith("chat", "a", "edited", [])
  composerProps().onMoveQueuedMessage("a", 1)
  expect(pane.onMoveQueuedMessage).toHaveBeenCalledWith("chat", "a", 1)
  expect(composerProps().sendingQueuedMessageId).toBe("a")
})

it("hides queue reordering when the pane has no move handler", () => {
  act(() => root.render(createElement(SessionPane, props())))
  expect(composerProps().onMoveQueuedMessage).toBeUndefined()
})
