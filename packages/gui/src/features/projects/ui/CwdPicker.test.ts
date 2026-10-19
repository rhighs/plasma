// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { CwdPicker } from "./CwdPicker"

let root: Root
let container: HTMLElement
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  const stored = new Map<string, string>()
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  })
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})
afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

it("offers an empty hint and Open folder when there are no recents", () => {
  const onOpenFolder = vi.fn()
  act(() => root.render(createElement(CwdPicker, { cwd: "", recents: [], onCwdChange: vi.fn(), onOpenFolder })))
  act(() => container.querySelector("button")!.click())
  const menu = document.querySelector("[data-cwd-picker]")!
  expect(menu.textContent).toContain("No recent projects")
  const open = [...menu.querySelectorAll("button")].find((b) => b.textContent?.includes("Open folder"))!
  act(() => open.click())
  expect(onOpenFolder).toHaveBeenCalledOnce()
  expect(document.querySelector("[data-cwd-picker]")).toBeNull()
})
