// @vitest-environment happy-dom
import { act, createElement, useState } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { LAYER } from "../lib/layers"
import { SearchableSelect } from "./SearchableSelect"

let root: Root
let container: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  )
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  document.body.querySelectorAll("[data-dialog-popover]").forEach((element) => element.parentElement?.remove())
  vi.unstubAllGlobals()
})

it("raises menus above a containing modal by default", async () => {
  await act(async () => {
    root.render(
      createElement(
        "div",
        { role: "dialog" },
        createElement(SearchableSelect, {
          label: "Agent",
          value: "codex",
          options: [
            { value: "codex", label: "Codex" },
            { value: "claude", label: "Claude" },
          ],
          onChange: vi.fn(),
        }),
      ),
    )
  })

  const trigger = container.querySelector<HTMLButtonElement>("button")!
  await act(async () => trigger.click())

  const menu = document.body.querySelector<HTMLElement>('[aria-label="Agent options"]')
  expect(menu).not.toBeNull()
  expect(menu!.parentElement!.style.zIndex).toBe(String(LAYER.dialogPopover))
})

it("does not scroll the page when a compact menu opens", async () => {
  const scrollIntoView = vi.spyOn(HTMLElement.prototype, "scrollIntoView")
  await act(async () => {
    root.render(
      createElement(SearchableSelect, {
        label: "Timeout",
        value: "60",
        variant: "pill",
        searchable: false,
        options: [
          { value: "30", label: "30 sec" },
          { value: "60", label: "1 min" },
          { value: "120", label: "2 min" },
          { value: "300", label: "5 min" },
        ],
        onChange: vi.fn(),
      }),
    )
  })

  const trigger = container.querySelector<HTMLButtonElement>("button")!
  await act(async () => trigger.click())
  await act(async () => {
    await Promise.resolve()
  })

  expect(scrollIntoView).not.toHaveBeenCalled()
  const option = document.body.querySelector('[role="option"]')
  expect(option?.className).toContain("h-7")
})

it.each([true, false])("advertises the dialog popup with searchable=%s", async (searchable) => {
  await act(async () => {
    root.render(
      createElement(SearchableSelect, {
        label: "Model",
        value: "one",
        searchable,
        options: [{ value: "one", label: "One" }],
        onChange: vi.fn(),
      }),
    )
  })

  const trigger = container.querySelector<HTMLButtonElement>("button")!
  expect(trigger.getAttribute("role")).toBe("combobox")
  expect(trigger.getAttribute("aria-haspopup")).toBe("dialog")
  await act(async () => trigger.click())

  const popup = document.body.querySelector<HTMLElement>('[role="dialog"][data-dialog-popover]')!
  const listbox = popup.querySelector<HTMLElement>('[role="listbox"]')!
  expect(trigger.getAttribute("aria-controls")).toBe(popup.id)
  expect(listbox.getAttribute("aria-multiselectable")).toBeNull()
  if (searchable) {
    const search = popup.querySelector<HTMLInputElement>('[role="combobox"]')!
    expect(search.getAttribute("aria-controls")).toBe(listbox.id)
  }
})

it("marks a multiple listbox and updates selected options when toggled", async () => {
  function MultipleSelect() {
    const [value, setValue] = useState(["one"])
    return createElement(SearchableSelect, {
      label: "Models",
      value,
      multiple: true,
      options: [
        { value: "one", label: "One" },
        { value: "two", label: "Two" },
      ],
      onChange: setValue,
    })
  }
  await act(async () => root.render(createElement(MultipleSelect)))
  const trigger = container.querySelector<HTMLButtonElement>("button")!
  await act(async () => trigger.click())

  const listbox = document.body.querySelector<HTMLElement>('[role="listbox"]')!
  const options = listbox.querySelectorAll<HTMLButtonElement>('[role="option"]')
  expect(listbox.getAttribute("aria-multiselectable")).toBe("true")
  expect(options[0]?.getAttribute("aria-selected")).toBe("true")
  expect(options[1]?.getAttribute("aria-selected")).toBe("false")

  await act(async () => options[1]!.click())
  expect(options[0]?.getAttribute("aria-selected")).toBe("true")
  expect(options[1]?.getAttribute("aria-selected")).toBe("true")
  expect(document.body.contains(listbox)).toBe(true)

  await act(async () => options[0]!.click())
  expect(options[0]?.getAttribute("aria-selected")).toBe("false")
  expect(options[1]?.getAttribute("aria-selected")).toBe("true")
  expect(trigger.getAttribute("aria-label")).toBe("Models: Two")
})

it("supports listbox navigation, typeahead, selection, and focus restoration", async () => {
  const onChange = vi.fn()
  await act(async () => {
    root.render(
      createElement(SearchableSelect, {
        label: "Format",
        value: "alpha",
        searchable: false,
        options: [
          { value: "alpha", label: "Alpha" },
          { value: "bravo", label: "Bravo" },
          { value: "charlie", label: "Charlie" },
        ],
        onChange,
      }),
    )
  })

  const trigger = container.querySelector<HTMLButtonElement>("button")!
  await act(async () => trigger.click())
  const listbox = document.body.querySelector<HTMLElement>('[role="listbox"]')!
  await act(async () => listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true })))
  expect(listbox.getAttribute("aria-activedescendant")).toContain("option-2")
  await act(async () => listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "b", bubbles: true })))
  expect(listbox.getAttribute("aria-activedescendant")).toContain("option-1")
  await act(async () => listbox.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true })))
  expect(onChange).toHaveBeenCalledWith("bravo")
  await act(async () => listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })))
  expect(document.body.querySelector('[role="listbox"]')).toBeNull()
  expect(document.activeElement).toBe(trigger)
})

it("leaves Home and End available for editing a searchable query", async () => {
  await act(async () => {
    root.render(
      createElement(SearchableSelect, {
        label: "Model",
        value: "one",
        options: [
          { value: "one", label: "One" },
          { value: "two", label: "Two" },
        ],
        onChange: vi.fn(),
      }),
    )
  })
  await act(async () => container.querySelector<HTMLButtonElement>("button")!.click())
  const search = document.body.querySelector<HTMLInputElement>('[role="combobox"]')!
  const event = new KeyboardEvent("keydown", { key: "Home", bubbles: true, cancelable: true })
  await act(async () => search.dispatchEvent(event))
  expect(event.defaultPrevented).toBe(false)
})

it("participates in native required validation and opens the invalid control", async () => {
  const submit = vi.fn()
  function RequiredSelect() {
    const [value, setValue] = useState("")
    return createElement(
      "form",
      {
        onSubmit: (event) => {
          event.preventDefault()
          submit()
        },
      },
      createElement(SearchableSelect, {
        label: "Required format",
        value,
        required: true,
        searchable: false,
        options: [{ value: "json", label: "JSON" }],
        onChange: setValue,
      }),
      createElement("button", { type: "submit" }, "Submit"),
    )
  }
  await act(async () => root.render(createElement(RequiredSelect)))
  const form = container.querySelector("form")!
  await act(async () => expect(form.checkValidity()).toBe(false))
  await act(async () => form.requestSubmit())
  expect(submit).not.toHaveBeenCalled()
  expect(document.body.querySelector('[role="listbox"]')).not.toBeNull()

  await act(async () => document.body.querySelector<HTMLButtonElement>('[role="option"]')!.click())
  expect(form.checkValidity()).toBe(true)
  await act(async () => form.requestSubmit())
  expect(submit).toHaveBeenCalledOnce()
})

it("returns focus to the trigger before native Tab leaves a portalled menu", async () => {
  await act(async () => {
    root.render(
      createElement(
        "div",
        null,
        createElement("button", { type: "button" }, "Before"),
        createElement(SearchableSelect, {
          label: "Tab order",
          value: "one",
          searchable: false,
          options: [{ value: "one", label: "One" }],
          onChange: vi.fn(),
        }),
        createElement("button", { type: "button" }, "After"),
      ),
    )
  })
  const trigger = container.querySelectorAll<HTMLButtonElement>("button")[1]!
  await act(async () => trigger.click())
  const listbox = document.body.querySelector<HTMLElement>('[role="listbox"]')!
  const tab = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true })
  await act(async () => listbox.dispatchEvent(tab))
  expect(tab.defaultPrevented).toBe(false)
  expect(document.activeElement).toBe(trigger)

  await act(async () => trigger.click())
  const reopened = document.body.querySelector<HTMLElement>('[role="listbox"]')!
  const shiftTab = new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true })
  await act(async () => reopened.dispatchEvent(shiftTab))
  expect(shiftTab.defaultPrevented).toBe(false)
  expect(document.activeElement).toBe(trigger)
})
