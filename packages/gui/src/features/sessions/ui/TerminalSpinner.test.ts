// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { TerminalSpinner } from "./TerminalSpinner"

let root: Root
let container: HTMLDivElement

const setHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", { configurable: true, value: hidden })
  document.dispatchEvent(new Event("visibilitychange"))
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.useFakeTimers()
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  delete (document as { hidden?: boolean }).hidden
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const render = (n: number) =>
  act(() =>
    root.render(
      createElement(
        "div",
        null,
        Array.from({ length: n }, (_, i) => createElement(TerminalSpinner, { key: i })),
      ),
    ),
  )

describe("TerminalSpinner", () => {
  it("shares one timer across many spinners and clears it on unmount", () => {
    render(40)
    expect(vi.getTimerCount()).toBe(1)
    act(() => root.render(createElement("div")))
    expect(vi.getTimerCount()).toBe(0)
  })

  it("advances all spinners together", () => {
    render(3)
    const first = container.textContent
    act(() => void vi.advanceTimersByTime(80))
    expect(container.textContent).not.toBe(first)
    expect(new Set([...container.querySelectorAll("span")].map((s) => s.textContent)).size).toBe(1)
  })

  it("parks while hidden and resumes when visible", () => {
    render(2)
    act(() => setHidden(true))
    expect(vi.getTimerCount()).toBe(0)
    act(() => setHidden(false))
    expect(vi.getTimerCount()).toBe(1)
  })
})
