// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { ADD_TO_CHAT_EVENT, type AddToChatRequest } from "../../sessions/model/quoteDraft"
import { newEditorPane, newFileTab } from "../../workspace/model/layout"
import { DiagramPreview } from "./DiagramPreview"
import { FilePane } from "./FilePane"

const DIAGRAM_READY_TIMEOUT = 10_000
const DIAGRAM_TEST_TIMEOUT = 20_000

const { render, invoke } = vi.hoisted(() => ({
  render: vi.fn(async (_id: string, src: string) => {
    if (src.includes("BAD")) throw new Error("Parse error on line 1")
    return { svg: `<svg data-src="${src.length}"><text>${src.split("\n")[1] ?? src}</text></svg>` }
  }),
  invoke: vi.fn(async (command: string) => {
    if (command === "read_text_file") return "graph TD\n  AB"
    if (command === "git_diff_files") return { files: [] }
    if (command === "git_file_diff") return { original: "", current: "", binary: false, tooLarge: false }
    if (command === "stat_files") return []
    throw new Error(`Unexpected command: ${command}`)
  }),
}))

vi.mock("mermaid", () => ({ default: { initialize: vi.fn(), render } }))
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  invoke,
}))

let container: HTMLDivElement
let root: Root
let events: AddToChatRequest[]

const onAdd = (e: Event) => events.push((e as CustomEvent<AddToChatRequest>).detail)
const q = (sel: string) => container.querySelector<HTMLElement>(sel)
const btn = (text: string) =>
  [...document.body.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.includes(text))!

const settle = () =>
  act(async () => {
    await vi.dynamicImportSettled()
    await new Promise((res) => setTimeout(res, 20))
  })

const mount = async (source: string) => {
  await act(async () => root.render(createElement(DiagramPreview, { source, relPath: "docs/arch.mmd" })))
  await settle()
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined })
  events = []
  render.mockClear()
  window.addEventListener(ADD_TO_CHAT_EVENT, onAdd)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  window.removeEventListener(ADD_TO_CHAT_EVENT, onAdd)
  vi.unstubAllGlobals()
})

it(
  "opens a .mmd file in the editor pane and renders its source",
  async () => {
    const path = "/repo/docs/arch.mmd"
    await act(async () =>
      root.render(
        createElement(FilePane, {
          pane: newEditorPane(newFileTab(path, "/repo")),
          focused: true,
          dirtyFileIds: new Set<string>(),
          fileErrorCounts: new Map<string, number>(),
          sessions: [],
          onFocus: () => {},
          onSelectFile: () => {},
          onCloseFile: () => {},
          onCloseOtherFiles: () => {},
          onDirtyChange: () => {},
          onErrorCountChange: () => {},
          onReorderFiles: () => {},
          onOpenFile: () => {},
          onUpdatePlan: () => {},
          onBuildPlan: () => {},
          editorNavigation: null,
        }),
      ),
    )
    await vi.waitFor(
      async () => {
        await settle()
        expect(q('[data-testid="diagram-render"]')?.innerHTML).toContain("AB")
      },
      { timeout: DIAGRAM_READY_TIMEOUT },
    )
    expect(q('[aria-label="Markdown view"]')).not.toBeNull()
  },
  DIAGRAM_TEST_TIMEOUT,
)

it("keeps the last good render and shows the parse error for a broken edit, then recovers", async () => {
  await mount("graph TD\n  AB")
  expect(q('[data-testid="diagram-render"]')?.innerHTML).toContain("AB")

  await mount("graph TD\n  BAD")
  expect(q('[role="alert"]')?.textContent).toContain("Parse error")
  expect(q('[data-testid="diagram-render"]')?.innerHTML).toContain("AB")

  await mount("graph TD\n  AC")
  expect(q('[role="alert"]')).toBeNull()
  expect(q('[data-testid="diagram-render"]')?.innerHTML).toContain("AC")
})

it("an empty diagram shows no render and an empty notice", async () => {
  await mount("graph TD\n  AB")
  await mount("  ")
  expect(q('[data-testid="diagram-render"]')).toBeNull()
  expect(q('[role="alert"]')?.textContent).toBe("Empty diagram")
})

it("ignores an older render that resolves after a newer one", async () => {
  let release: (v: { svg: string }) => void = () => undefined
  render.mockImplementationOnce(() => new Promise((res) => (release = res)))
  await mount("graph TD\n  SLOW")
  await mount("graph TD\n  FAST")
  await act(async () => release({ svg: "<svg><text>SLOW</text></svg>" }))
  await settle()
  expect(q('[data-testid="diagram-render"]')?.innerHTML).toContain("FAST")
  expect(q('[data-testid="diagram-render"]')?.innerHTML).not.toContain("SLOW")
})

it("asks the AI to edit with the current unsaved source", async () => {
  await mount("graph TD\n  AB")
  await act(async () => btn("Ask AI to edit").click())
  expect(events).toHaveLength(1)
  expect(events[0].mode).toBe("plain")
  expect(events[0].text).toContain("docs/arch.mmd")
  expect(events[0].text).toContain("```mermaid\ngraph TD\n  AB\n```")
})

it("hands a drawn sketch to the chat as an attachment tied to the diagram file", async () => {
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    fillRect: vi.fn(),
    beginPath: vi.fn(),
    moveTo: vi.fn(),
    lineTo: vi.fn(),
    stroke: vi.fn(),
    arc: vi.fn(),
    fill: vi.fn(),
  } as unknown as CanvasRenderingContext2D)
  vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((cb) =>
    cb(new Blob([new Uint8Array(8)], { type: "image/png" })),
  )
  await mount("graph TD\n  AB")
  await act(async () => btn("Sketch to diagram").click())
  const canvas = document.body.querySelector<HTMLElement>('[aria-label="Sketch canvas"]')!
  const fire = (type: string, x: number, y: number) =>
    act(async () => {
      canvas.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: y }))
    })
  await fire("pointerdown", 10, 10)
  await fire("pointermove", 60, 40)
  await fire("pointerup", 60, 40)
  await act(async () => btn("Attach sketch").click())
  await settle()

  expect(events).toHaveLength(1)
  expect(events[0].text).toContain("docs/arch.mmd")
  expect(events[0].files?.map((f) => f.name)).toEqual(["sketch.png"])
  expect(document.body.querySelector('[role="dialog"]')).toBeNull()
})
