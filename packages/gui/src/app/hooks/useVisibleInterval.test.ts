// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { useVisibleInterval } from "./useVisibleInterval"

let root: Root
let container: HTMLDivElement

const setHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", { configurable: true, value: hidden })
  document.dispatchEvent(new Event("visibilitychange"))
}

const Probe = ({ fn, enabled = true }: { fn: () => void; enabled?: boolean }) => {
  useVisibleInterval(fn, 1000, enabled)
  return null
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

describe("useVisibleInterval", () => {
  it("ticks while visible", () => {
    const fn = vi.fn()
    act(() => root.render(createElement(Probe, { fn })))
    vi.advanceTimersByTime(3000)
    expect(fn).toHaveBeenCalledTimes(3)
  })

  it("holds no timer while hidden and catches up once on resume", () => {
    const fn = vi.fn()
    act(() => root.render(createElement(Probe, { fn })))
    act(() => setHidden(true))
    expect(vi.getTimerCount()).toBe(0)
    vi.advanceTimersByTime(60_000)
    expect(fn).not.toHaveBeenCalled()
    act(() => setHidden(false))
    expect(fn).toHaveBeenCalledTimes(1)
    expect(vi.getTimerCount()).toBe(1)
    vi.advanceTimersByTime(1000)
    expect(fn).toHaveBeenCalledTimes(2)
  })

  it("never arms a timer when mounted hidden or disabled, and cleans up on unmount", () => {
    setHidden(true)
    act(() => root.render(createElement(Probe, { fn: vi.fn() })))
    expect(vi.getTimerCount()).toBe(0)
    setHidden(false)
    act(() => root.render(createElement(Probe, { fn: vi.fn(), enabled: false })))
    expect(vi.getTimerCount()).toBe(0)
    act(() => root.render(createElement(Probe, { fn: vi.fn() })))
    expect(vi.getTimerCount()).toBe(1)
    act(() => root.unmount())
    expect(vi.getTimerCount()).toBe(0)
    root = createRoot(container)
  })
})
