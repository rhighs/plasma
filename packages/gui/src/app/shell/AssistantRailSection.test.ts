// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { createAssistant } from "../../features/assistants/model/assistant"
import { AssistantRailSection } from "./AssistantRailSection"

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

function render(props: Partial<Parameters<typeof AssistantRailSection>[0]> = {}) {
  act(() =>
    root.render(
      createElement(AssistantRailSection, {
        states: new Map(),
        onOpen: () => {},
        onDelete: () => {},
        ...props,
      }),
    ),
  )
}

it("shows a neutral empty state without creating a local assistant", () => {
  render()
  expect(container.textContent).toContain("No assistants here yet. Open a project to start a session.")
  expect(container.querySelector('[aria-label="Meet Assistants"]')).toBeNull()
  expect(container.querySelector('[aria-label="New assistant"]')).toBeNull()
  expect(container.querySelector("button")).toBeNull()
})

it("keeps existing local assistants accessible and labeled, without a creation button", () => {
  createAssistant()
  render()
  expect(container.textContent).toContain("Legacy local assistants · not server-scheduled · export in Settings")
  expect(container.querySelectorAll('[aria-label="New assistant"]')).toHaveLength(0)
  expect(container.querySelector('[aria-label="Assistant options"]')).toBeNull()
})

it("counts an assistant's unread replies, except the one open", () => {
  const assistant = createAssistant()
  const badge = () => container.querySelector("[data-assistant-unread]")
  render({ unseenCounts: new Map([[assistant.id, 3]]) })
  expect(badge()?.textContent).toBe("3")
  expect(container.querySelector(`[aria-label*="3 new replies"]`)).not.toBeNull()

  render({ unseenCounts: new Map([[assistant.id, 120]]) })
  expect(badge()?.textContent).toBe("99+")

  render({ activeId: assistant.id, unseenCounts: new Map([[assistant.id, 3]]) })
  expect(badge()).toBeNull()
})
