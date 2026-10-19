// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import {
  markHarnessAvailabilityProbed,
  setHarnessAvailability,
} from "../../../integrations/harness/core/availabilityState"
import { resetHarnessModelOverlays, setHarnessModels } from "../model/models"
import { EmptySession } from "./EmptySession"

vi.mock("../../providers/ui/ConnectProviderDialog", () => ({
  ConnectProviderDialog: () => createElement("div", { "data-connect-dialog": true }),
}))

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
  resetHarnessModelOverlays()
  setHarnessAvailability({ supercode: false, claude: false, codex: false })
  vi.unstubAllGlobals()
})

function render() {
  act(() => root.render(createElement(EmptySession, { cwd: "/work/demo", composer: createElement("div") })))
}

it("offers to connect a provider when no model is available and opens the dialog", () => {
  markHarnessAvailabilityProbed()
  act(() => setHarnessModels("supercode", []))
  render()
  expect(container.textContent).toContain("Connect a model provider to start")
  const button = [...container.querySelectorAll("button")].find((b) => b.textContent === "Connect provider")!
  act(() => button.click())
  expect(document.querySelector("[data-connect-dialog]")).not.toBeNull()
})

it("stays quiet when models exist", () => {
  markHarnessAvailabilityProbed()
  act(() => setHarnessModels("supercode", [{ id: "supercode:a", harness: "supercode", name: "A", nativeId: "a" }]))
  render()
  expect(container.textContent).not.toContain("Connect a model provider")
})
