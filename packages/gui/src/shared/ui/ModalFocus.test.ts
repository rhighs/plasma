// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { ModalPanel } from "./Modal"

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
})
afterEach(() => {
  vi.unstubAllGlobals()
})

it("returns focus to the previously focused element on close", () => {
  const trigger = document.createElement("button")
  const host = document.createElement("div")
  document.body.append(trigger, host)
  trigger.focus()
  const root = createRoot(host)
  act(() => root.render(createElement(ModalPanel, { title: "T", onClose: vi.fn(), children: "Body" })))
  expect(document.activeElement).not.toBe(trigger)
  act(() => root.unmount())
  expect(document.activeElement).toBe(trigger)
  trigger.remove()
  host.remove()
})
