// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, expect, it, vi } from "vitest"
import { ADD_TO_CHAT_EVENT, type AddToChatRequest } from "../../sessions/model/quoteDraft"
import { EditorSelectionMenu, type EditorSelectionTarget } from "./EditorSelectionMenu"

const target: EditorSelectionTarget = {
  rect: new DOMRect(10, 10, 20, 10),
  anchor: {
    path: "src/a.ts",
    scope: "abc123",
    side: "new",
    startLine: 4,
    endLine: 4,
    lines: [{ mark: "+", side: "new", num: 4, text: "const x = 1" }],
  },
}

const sent: AddToChatRequest[] = []
const onAdd = (event: Event) => sent.push((event as CustomEvent<AddToChatRequest>).detail)

afterEach(() => {
  sent.length = 0
  document.body.innerHTML = ""
})

function mount(isStale: () => boolean, onDismiss = vi.fn()) {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  const container = document.createElement("div")
  document.body.append(container)
  const root = createRoot(container)
  const render = (selection: EditorSelectionTarget | null) =>
    act(() => root.render(createElement(EditorSelectionMenu, { selection, isStale, onDismiss })))
  render(target)
  return { root, render, onDismiss }
}

const button = (label: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent?.includes(label)) as HTMLButtonElement

const type = (el: HTMLTextAreaElement, value: string) =>
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(el, value)
    el.dispatchEvent(new Event("input", { bubbles: true }))
  })

it("stages a selection-only context without a comment", () => {
  window.addEventListener(ADD_TO_CHAT_EVENT, onAdd)
  const { root, onDismiss } = mount(() => false)
  act(() => button("Add to chat").click())
  window.removeEventListener(ADD_TO_CHAT_EVENT, onAdd)
  expect(sent).toHaveLength(1)
  expect(sent[0]!.text).toBe("@src/a.ts (line 4) [abc123]\n\n> +const x = 1")
  expect(onDismiss).toHaveBeenCalled()
  act(() => root.unmount())
})

it("stages the comment with Cmd+Enter and never sends on its own", () => {
  window.addEventListener(ADD_TO_CHAT_EVENT, onAdd)
  const { root } = mount(() => false)
  act(() => button("Comment").click())
  const area = document.querySelector("textarea")!
  type(area, "needs a guard")
  act(() => {
    area.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", metaKey: true, bubbles: true, cancelable: true }))
  })
  window.removeEventListener(ADD_TO_CHAT_EVENT, onAdd)
  expect(sent[0]!.mode).toBe("plain")
  expect(sent[0]!.text.endsWith("needs a guard")).toBe(true)
  act(() => root.unmount())
})

it("refuses a stale anchor, keeps the draft and restores it after dismissal", () => {
  window.addEventListener(ADD_TO_CHAT_EVENT, onAdd)
  const { root, render } = mount(() => true)
  act(() => button("Comment").click())
  type(document.querySelector("textarea")!, "keep me")
  act(() => button("Add to chat").click())
  expect(sent).toHaveLength(0)
  expect(document.querySelector('[role="alert"]')?.textContent).toContain("changed")
  expect((document.querySelector("textarea") as HTMLTextAreaElement).value).toBe("keep me")

  render(null)
  expect(document.querySelector("textarea")).toBeNull()
  render(target)
  expect((document.querySelector("textarea") as HTMLTextAreaElement).value).toBe("keep me")
  window.removeEventListener(ADD_TO_CHAT_EVENT, onAdd)
  act(() => root.unmount())
})
