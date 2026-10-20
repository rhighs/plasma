// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

const { DEFAULT_AVAILABLE } = vi.hoisted(() => ({
  DEFAULT_AVAILABLE: (harness: string) => harness === "claude",
}))

vi.mock("../../../integrations/harness/providers/supercode/serverHarnessCapabilities", () => ({
  getServerHarnessCapabilitiesSnapshot: () => 0,
  isServerHarnessReady: vi.fn(DEFAULT_AVAILABLE),
  refreshServerHarnessCapabilities: () => Promise.resolve(),
  subscribeServerHarnessCapabilities: () => () => undefined,
}))

import { SecondOpinionButton } from "./SecondOpinionButton"
import { isServerHarnessReady } from "../../../integrations/harness/providers/supercode/serverHarnessCapabilities"
import { resetHarnessModelOverlays, setHarnessModels } from "../model/models"

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  setHarnessModels("claude", [
    {
      id: "claude:review",
      harness: "claude",
      name: "Review Model",
      settings: [
        {
          id: "effort",
          label: "Reasoning",
          kind: "select",
          value: "high",
          options: [
            { value: "xhigh", label: "Extra High" },
            { value: "high", label: "High" },
            { value: "low", label: "Low" },
          ],
        },
      ],
    },
    {
      id: "claude:quick",
      harness: "claude",
      name: "Quick Model",
    },
  ])
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  resetHarnessModelOverlays()
  vi.mocked(isServerHarnessReady).mockImplementation(DEFAULT_AVAILABLE)
  container.remove()
  vi.unstubAllGlobals()
})

function hover(element: Element) {
  act(() => {
    element.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }))
  })
}

describe("secondary model target picker", () => {
  it("opens effort beside a hovered model and selects both atomically", () => {
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "codex",
          onPick,
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')!.click())
    const provider = [...document.querySelectorAll('[role="menuitem"]')].find((row) =>
      row.textContent?.includes("Claude Code"),
    )!
    hover(provider)

    const modelMenu = document.querySelector('[role="menu"][aria-label="Claude Code models"]')!
    const model = [...modelMenu.querySelectorAll('[role="menuitem"]')].find((row) =>
      row.textContent?.includes("Review Model"),
    )!
    hover(model)

    expect(onPick).not.toHaveBeenCalled()
    const effortMenu = document.querySelector('[role="menu"][aria-label="Review Model effort"]')!
    expect(effortMenu).toBeTruthy()
    const extraHigh = [...effortMenu.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]')].find(
      (option) => option.textContent === "Extra High",
    )!
    act(() => extraHigh.click())

    expect(onPick).toHaveBeenCalledWith({
      harness: "claude",
      model: "claude:review",
      modelSettings: { effort: "xhigh" },
    })
  })

  it("selects a model without effort directly", () => {
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "codex",
          onPick,
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')!.click())
    const provider = [...document.querySelectorAll('[role="menuitem"]')].find((row) =>
      row.textContent?.includes("Claude Code"),
    )!
    hover(provider)
    const quick = [
      ...document.querySelectorAll<HTMLButtonElement>(
        '[role="menu"][aria-label="Claude Code models"] [role="menuitem"]',
      ),
    ].find((row) => row.textContent?.includes("Quick Model"))!
    act(() => quick.click())

    expect(onPick).toHaveBeenCalledWith({
      harness: "claude",
      model: "claude:quick",
      modelSettings: {},
    })
  })

  it("hides the current model from a same-harness second opinion", () => {
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "claude",
          fromModel: "claude:review",
          onPick,
          includeCurrent: true,
          excludeFromModel: true,
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')!.click())
    const provider = [...document.querySelectorAll('[role="menuitem"]')].find((row) =>
      row.textContent?.includes("Claude Code"),
    )!
    hover(provider)

    const modelLabels = [
      ...document.querySelectorAll('[role="menu"][aria-label="Claude Code models"] [role="menuitem"]'),
    ].map((row) => row.textContent)
    expect(modelLabels.some((text) => text?.includes("Review Model"))).toBe(false)
    expect(modelLabels.some((text) => text?.includes("Quick Model"))).toBe(true)
  })

  it("keeps the second-opinion button available through the server model route", () => {
    setHarnessModels("claude", [{ id: "claude:review", harness: "claude", name: "Review Model" }])
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "claude",
          fromModel: "claude:review",
          onPick,
          includeCurrent: true,
          excludeFromModel: true,
        }),
      ),
    )

    const button = container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')
    expect(button).toBeTruthy()
    expect(button?.disabled).toBe(false)
  })

  it("keeps the button enabled for an installed provider whose catalog has not loaded yet", () => {
    // A server-ready harness can be selected before its presentation catalog
    // arrives, so the action does not become unavailable during refresh.
    vi.mocked(isServerHarnessReady).mockImplementation((harness: string) => harness === "codex")
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "claude",
          fromModel: "claude:main",
          onPick,
          includeCurrent: true,
          excludeFromModel: true,
        }),
      ),
    )

    const button = container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')
    expect(button).toBeTruthy()
    expect(button?.disabled).toBe(false)
  })

  it("uses the session directory when checking a server harness", () => {
    vi.mocked(isServerHarnessReady).mockImplementation(
      (harness, directory) => harness === "claude" && directory === "/project/one",
    )
    const onPick = vi.fn()
    act(() =>
      root.render(
        createElement(SecondOpinionButton, {
          from: "codex",
          directory: "/project/one",
          onPick,
        }),
      ),
    )

    expect(container.querySelector<HTMLButtonElement>('[aria-label="Second opinion"]')?.disabled).toBe(false)
    expect(isServerHarnessReady).toHaveBeenCalledWith("claude", "/project/one")
  })
})
