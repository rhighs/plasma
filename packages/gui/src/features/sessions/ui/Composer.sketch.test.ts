// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { Composer } from "./Composer"

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))

vi.mock("@tauri-apps/api/core", () => ({ invoke }))
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async () => () => undefined,
  }),
}))

let container: HTMLDivElement
let root: Root
let submit: ReturnType<typeof vi.fn>
let pngBytes: number

const byLabel = (label: string) => container.querySelector<HTMLElement>(`[aria-label="${label}"]`)!
const byText = (text: string) =>
  [...document.body.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.includes(text))!

const click = (el: HTMLElement) =>
  act(async () => {
    el.click()
  })

const pointer = (type: string, x: number, y: number) =>
  act(async () => {
    byLabel("Sketch canvas").dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: y }))
  })

const settle = () =>
  act(async () => {
    await new Promise((res) => setTimeout(res, 30))
  })

const openSketch = async () => {
  await click(byLabel("Add files or choose a mode"))
  await click(byText("Draw sketch"))
}

const drawLine = async () => {
  await pointer("pointerdown", 10, 10)
  await pointer("pointermove", 60, 40)
  await pointer("pointerup", 60, 40)
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  submit = vi.fn()
  pngBytes = 8
  invoke.mockReset()
  invoke.mockResolvedValue([])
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
    cb(new Blob([new Uint8Array(pngBytes)], { type: "image/png" })),
  )
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
  act(() => {
    root.render(
      createElement(Composer, {
        focused: false,
        harness: "codex",
        model: "",
        runtimeMode: "supervised",
        executionCwd: "/repo",
        hideTopBar: true,
        onFocus: vi.fn(),
        onCwdChange: vi.fn(),
        onModelChange: vi.fn(),
        onRuntimeModeChange: vi.fn(),
        onSubmit: submit,
      }),
    )
  })
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it("draws a sketch, attaches it as a png and submits it with the message", async () => {
  await openSketch()
  expect(byText("Attach sketch").disabled).toBe(true)
  await drawLine()
  expect(byText("Attach sketch").disabled).toBe(false)
  await click(byText("Attach sketch"))
  await settle()

  expect(container.querySelector('[role="dialog"]')).toBeNull()
  expect(container.querySelectorAll('[aria-label^="Remove "]')).toHaveLength(1)
  await act(async () => byLabel("Send").click())
  expect(submit.mock.calls[0][1]).toEqual([
    expect.objectContaining({ name: "sketch.png", mimeType: "image/png", kind: "image" }),
  ])
})

it("cancels without attaching and keeps undo/clear from attaching an empty sketch", async () => {
  await openSketch()
  await drawLine()
  await click(byText("Undo"))
  expect(byText("Attach sketch").disabled).toBe(true)
  await click(byText("Redo"))
  expect(byText("Attach sketch").disabled).toBe(false)
  await click(byText("Clear"))
  expect(byText("Attach sketch").disabled).toBe(true)
  await click(byText("Cancel"))

  expect(container.querySelector('[role="dialog"]')).toBeNull()
  expect(container.querySelectorAll('[aria-label^="Remove "]')).toHaveLength(0)
})

it("keeps the dialog open with an error when the sketch is over the size limit", async () => {
  pngBytes = 20 * 1024 * 1024 + 1
  await openSketch()
  await drawLine()
  await click(byText("Attach sketch"))
  await settle()

  expect(container.querySelector('[role="alert"]')?.textContent).toContain("attachment limit")
  expect(container.querySelector('[role="dialog"]')).not.toBeNull()
  expect(container.querySelectorAll('[aria-label^="Remove "]')).toHaveLength(0)
})

it("attaches files carried by an add-to-chat request once", async () => {
  const onConsumed = vi.fn()
  const file = new File([new Uint8Array(8)], "sketch.png", { type: "image/png" })
  const props = {
    focused: false,
    harness: "codex",
    model: "",
    runtimeMode: "supervised" as const,
    executionCwd: "/repo",
    hideTopBar: true,
    onFocus: vi.fn(),
    onCwdChange: vi.fn(),
    onModelChange: vi.fn(),
    onRuntimeModeChange: vi.fn(),
    onSubmit: submit,
    onQuoteRequestConsumed: onConsumed,
    quoteRequest: { id: 7, text: "Turn this into Mermaid", mode: "plain" as const, files: [file] },
  }
  await act(async () => root.render(createElement(Composer, props)))
  await settle()
  await act(async () => root.render(createElement(Composer, { ...props })))
  await settle()

  expect(container.querySelectorAll('[aria-label^="Remove "]')).toHaveLength(1)
  expect(onConsumed).toHaveBeenCalledWith(7)
})
