// @vitest-environment happy-dom
import type { FormAnswer, FormValue } from "@supercode/client"
import { act, createElement, useState } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { ProviderFields } from "./ProviderFields"

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }))

let container: HTMLDivElement
let root: Root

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

it("keeps custom suggestions editable and lets custom multiselect values be removed", async () => {
  function Fields() {
    const [answer, setAnswer] = useState<FormAnswer>({ endpoint: "custom", tags: ["standard", "private"] })
    return createElement(ProviderFields, {
      fields: [
        {
          key: "endpoint",
          title: "Endpoint",
          type: "string",
          format: "uri",
          required: true,
          custom: true,
          options: [{ value: "https://hosted.example", label: "Hosted" }],
        },
        {
          key: "tags",
          title: "Tags",
          type: "multiselect",
          custom: true,
          options: [{ value: "standard", label: "Standard" }],
        },
      ],
      answer,
      onChange: (key, value) => setAnswer((current) => ({ ...current, [key]: value as FormValue })),
      onError: vi.fn(),
    })
  }
  await act(async () => root.render(createElement(Fields)))

  const endpoint = container.querySelector<HTMLInputElement>('input[aria-labelledby="provider-endpoint-label"]')!
  expect(endpoint.type).toBe("url")
  expect(endpoint.value).toBe("custom")
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(endpoint, "https://typed.example")
    endpoint.dispatchEvent(new Event("input", { bubbles: true }))
  })
  expect(endpoint.value).toBe("https://typed.example")

  const tags = [...container.querySelectorAll<HTMLElement>('[role="combobox"]')].find((element) =>
    element.getAttribute("aria-label")?.startsWith("Tags:"),
  )!
  await act(async () => tags.click())
  const privateOption = [...document.body.querySelectorAll<HTMLButtonElement>('[role="option"]')].find((option) =>
    option.textContent?.includes("private"),
  )!
  await act(async () => privateOption.click())
  expect(tags.getAttribute("aria-label")).toContain("Standard")
  expect(tags.getAttribute("aria-label")).not.toContain("private")
})
