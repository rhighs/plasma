// @vitest-environment happy-dom
import { act, createElement, type CSSProperties, type ReactNode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

vi.mock("../../../integrations/harness/core/availability", () => ({
  getHarnessAvailabilitySnapshot: () => 0,
  hasProbedHarnessAvailability: () => true,
  isHarnessAvailable: () => true,
  probeHarnessAvailability: () => Promise.resolve(),
  subscribeHarnessAvailability: () => () => undefined,
}))

vi.mock("../../../integrations/harness/core/registry", () => ({
  refreshHarnessCatalogs: () => Promise.resolve(),
}))

vi.mock("../../../shared/ui/Popover", () => ({
  Popover: ({
    children,
    role,
    className,
    tabIndex,
    onKeyDown,
    ...props
  }: {
    children: ReactNode
    role?: string
    className?: string
    tabIndex?: number
    onKeyDown?: React.KeyboardEventHandler<HTMLDivElement>
    minHeight?: number
    maxHeight?: number
    style?: CSSProperties
    anchor?: unknown
    side?: string
    "aria-label"?: string
    "data-model-picker"?: boolean
  }) =>
    createElement(
      "div",
      {
        role,
        className,
        tabIndex,
        onKeyDown,
        style: props.style,
        "data-min-height": props.minHeight,
        "data-max-height": props.maxHeight,
        "data-anchor-element":
          props.anchor instanceof HTMLElement ||
          (typeof props.anchor === "object" &&
            props.anchor != null &&
            "current" in props.anchor &&
            props.anchor.current instanceof HTMLElement)
            ? "true"
            : "false",
        "data-side": props.side,
        "aria-label": props["aria-label"],
        "data-model-picker": props["data-model-picker"] ? "" : undefined,
      },
      children,
    ),
}))

import { ModelControlPills, ModelPicker, modelSourceLabel } from "./ModelPicker"
import {
  resetHarnessModelOverlays,
  resolveModel,
  saveRecentModelChoice,
  setHarnessModels,
  setSupercodeCatalogError,
} from "../model/models"

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  localStorage.clear()
  resetHarnessModelOverlays()
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  resetHarnessModelOverlays()
  container.remove()
  vi.unstubAllGlobals()
})

function hover(element: Element) {
  act(() => {
    element.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }))
  })
}

function contextMenu(element: Element) {
  act(() => {
    element.dispatchEvent(
      new MouseEvent("contextmenu", {
        bubbles: true,
        cancelable: true,
        clientX: 120,
        clientY: 80,
      }),
    )
  })
}

function keyDown(target: EventTarget, key: string) {
  act(() => {
    target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }))
  })
}

function inputText(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!
  act(() => {
    setter.call(input, value)
    input.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

describe("model picker", () => {
  it("shows the server default rather than the first model and keeps a failed catalog visibly failed", () => {
    setHarnessModels(
      "supercode",
      [
        {
          id: "supercode:custom/alpha",
          harness: "supercode",
          name: "Alpha",
          provider: { id: "custom", name: "Custom" },
        },
        {
          id: "supercode:custom/omega",
          harness: "supercode",
          name: "Omega",
          provider: { id: "custom", name: "Custom" },
        },
      ],
      "supercode:custom/omega",
    )
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "supercode",
          model: "supercode:default",
          values: {},
          hideSettings: true,
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )
    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!
    expect(trigger.textContent).toBe("Omega")
    act(() => trigger.click())
    expect(container.textContent).toContain("provider credentials are not verified")
    act(() => setSupercodeCatalogError("Catalog refresh failed"))
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("Catalog refresh failed")
    expect(trigger.textContent).toBe("Omega")
  })

  it("does not present a fabricated model when the server has no configured models", () => {
    setHarnessModels("supercode", [])
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "supercode",
          model: "supercode:default",
          values: {},
          hideSettings: true,
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )
    expect(container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')?.textContent).toContain(
      "unavailable",
    )
    act(() => container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')?.click())
    expect(container.querySelectorAll('[role="option"]')).toHaveLength(0)
  })

  it("keeps a removed Supercode model visibly unavailable rather than silently choosing another provider", () => {
    setHarnessModels("supercode", [
      { id: "supercode:custom/chat", harness: "supercode", name: "Chat", provider: { id: "custom", name: "Custom" } },
    ])
    expect(resolveModel("supercode", "supercode:other/deleted")).toMatchObject({
      id: "supercode:other/deleted",
      name: "Unavailable · other/deleted",
    })
  })
  it("shows the model name and effort in the combined picker", () => {
    setHarnessModels("claude", [
      {
        id: "claude:sonnet-5",
        harness: "claude",
        name: "Sonnet 5",
        nativeId: "sonnet-5",
        settings: [
          {
            id: "effort",
            label: "Reasoning",
            kind: "select",
            value: "high",
            options: [
              { value: "xhigh", label: "Extra High" },
              { value: "high", label: "High" },
              { value: "medium", label: "Medium" },
              { value: "low", label: "Low" },
            ],
          },
          {
            id: "fast",
            label: "Fast",
            kind: "toggle",
            value: "false",
            options: [
              { value: "true", label: "On" },
              { value: "false", label: "Off" },
            ],
          },
        ],
      },
      {
        id: "claude:opus-5",
        harness: "claude",
        name: "Opus 5",
        nativeId: "opus-5",
      },
    ])
    const onChange = vi.fn()
    const onSettingsChange = vi.fn()
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:sonnet-5",
          values: { effort: "high" },
          onChange,
          onSettingsChange,
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    expect(trigger.textContent).toBe("Sonnet 5High")
    expect(trigger.getAttribute("aria-label")).toBe("Claude Code Sonnet 5, effort High")
    expect(trigger.querySelector(".text-content\\/50")?.textContent).toBe("High")
    expect(trigger.querySelector("svg")).not.toBeNull()

    act(() => trigger.click())
    const modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    expect(modelRow.textContent).toContain("Sonnet 5")
    // Claude's mark is an image; the chevron is the row's only svg.
    expect(modelRow.querySelector("img")).not.toBeNull()
    expect(modelRow.querySelectorAll("svg")).toHaveLength(1)

    hover(modelRow)
    const modelFlyout = container.querySelector<HTMLElement>('[role="dialog"][aria-label="Models"]')!
    expect(modelFlyout.style.height).toBe("360px")
    expect(modelFlyout.dataset.minHeight).toBe("362")
    expect(modelFlyout.dataset.maxHeight).toBe("362")
    expect(
      [...modelFlyout.querySelectorAll("button")].some((button) => button.textContent?.includes("Connect provider")),
    ).toBe(true)
    expect(container.querySelector('[role="tablist"][aria-orientation="vertical"]')).not.toBeNull()
    expect(container.querySelector('[role="tab"][aria-label="Favorites"]')).not.toBeNull()
    expect(container.querySelector('[role="tab"][aria-label="Codex"]')).not.toBeNull()
    const claudeTab = container.querySelector<HTMLButtonElement>('[role="tab"][aria-label="Claude Code"]')!
    expect(claudeTab.className).toContain("rounded-md")
    expect(claudeTab.className).not.toContain("transition")
    act(() => claudeTab.click())
    expect(claudeTab.getAttribute("aria-selected")).toBe("true")
    expect([...container.querySelectorAll('[role="option"]')].some((option) => option.textContent === "Sonnet 5")).toBe(
      true,
    )
    const selectedOption = container.querySelector<HTMLButtonElement>('[role="option"][aria-selected="true"]')!
    const selectedRow = selectedOption.parentElement!
    const favoriteButton = selectedRow.querySelector<HTMLButtonElement>('button[aria-label="Add to favorites"]')!
    expect(favoriteButton.className).toContain("opacity-0")
    expect(favoriteButton.className).toContain("group-hover:opacity-100")
    expect(selectedRow.lastElementChild?.querySelector("svg")).not.toBeNull()
    const unselectedOption = container.querySelector<HTMLButtonElement>('[role="option"][aria-selected="false"]')!
    const unselectedRow = unselectedOption.parentElement!
    expect(unselectedRow.lastElementChild?.getAttribute("aria-label")).toBe("Add to favorites")
    expect(container.querySelector('input[aria-label="Search models"]')).not.toBeNull()

    const effortRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Effort"),
    )!
    hover(effortRow)
    const extraHigh = [...container.querySelectorAll<HTMLButtonElement>("button")].find(
      (button) => button.textContent === "Extra High",
    )!
    act(() => extraHigh.click())

    expect(onSettingsChange).toHaveBeenCalledWith({ effort: "xhigh" })
    expect(onChange).not.toHaveBeenCalled()
  })

  it.each([
    ["claude:opus-5", "Claude Opus 5 (1M context)", "Opus 5 (1M context)"],
    ["claude:opus-5-5", "Claude Opus 5.5 (1M context)", "Opus 5.5 (1M context)"],
    ["claude:opus-5-5", "Opus 5.5 (1M context)", "Opus 5.5 (1M context)"],
  ])("keeps %s version and context qualifier visible", (id, name, visible) => {
    setHarnessModels("claude", [{ id, harness: "claude", name }])
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: id,
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    expect(trigger.querySelector("span")?.textContent).toBe(visible)
    expect(trigger.getAttribute("aria-label")).toContain(name)
    expect(trigger.title).toContain(name)
  })

  it("lists Claude Opus 5.5 after Opus 5 in the built-in Claude catalog", () => {
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:opus-5-5",
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    expect(trigger.querySelector("span")?.textContent).toBe("Opus 5.5")
    expect(trigger.getAttribute("aria-label")).toContain("Claude Opus 5.5")
    expect(trigger.title).toContain("Claude Opus 5.5")

    act(() => trigger.click())
    const modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )
    if (modelRow) hover(modelRow)
    const options = [...container.querySelectorAll('[role="option"]')].map((option) => option.textContent)
    expect(options).toContain("Claude Opus 5.5")
    expect(options.indexOf("Claude Opus 5.5")).toBe(options.indexOf("Claude Opus 5") + 1)
  })

  it("shows a saved Claude version's settings when only its alias is live", () => {
    setHarnessModels("claude", [
      {
        id: "claude:opus",
        harness: "claude",
        name: "Opus 5.5",
        nativeId: "opus",
        aliasTarget: "claude-opus-5-5",
        settings: [
          {
            id: "effort",
            label: "Reasoning",
            kind: "select",
            value: "high",
            options: [{ value: "high", label: "High" }],
          },
          {
            id: "fast",
            label: "Fast",
            kind: "toggle",
            value: "false",
            options: [
              { value: "true", label: "On" },
              { value: "false", label: "Off" },
            ],
          },
        ],
      },
    ])
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:opus-5-5",
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!.click())
    const rows = [...container.querySelectorAll<HTMLButtonElement>("button")].map((button) => button.textContent ?? "")
    expect(rows.some((row) => row.startsWith("Effort"))).toBe(true)
    expect(rows.some((row) => row.startsWith("Fast"))).toBe(true)
  })

  it("groups provider-scoped models by provider and searches provider names", () => {
    setHarnessModels("supercode", [
      {
        id: "supercode:opencode-go/gpt-5.6-luna",
        harness: "supercode",
        name: "GPT-5.6 Luna",
        nativeId: "opencode-go/gpt-5.6-luna",
        provider: { id: "opencode-go", name: "OpenCode Go" },
      },
      {
        id: "supercode:openai/gpt-5.6-luna",
        harness: "supercode",
        name: "GPT-5.6 Luna",
        nativeId: "openai/gpt-5.6-luna",
        provider: { id: "openai", name: "OpenAI" },
      },
      {
        id: "supercode:openai/gpt-5.6-luna-fast",
        harness: "supercode",
        name: "GPT-5.6 Luna Fast",
        nativeId: "openai/gpt-5.6-luna-fast",
        provider: { id: "openai", name: "OpenAI" },
      },
    ])

    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "supercode",
          model: "supercode:opencode-go/gpt-5.6-luna",
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    expect(trigger.getAttribute("aria-label")).toBe("OpenCode Go, GPT-5.6 Luna")
    act(() => trigger.click())
    const modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    hover(modelRow)

    expect([...container.querySelectorAll('[role="group"]')].map((group) => group.getAttribute("aria-label"))).toEqual([
      "OpenCode Go",
      "OpenAI",
    ])
    expect(container.querySelector('[role="group"][aria-label="OpenCode Go"]')?.textContent).toContain("GPT-5.6 Luna")
    expect(container.querySelector('[role="option"][aria-label="GPT-5.6 Luna, OpenCode Go"]')).not.toBeNull()
    expect(container.querySelector('[role="group"][aria-label="OpenAI"]')?.textContent).toContain("GPT-5.6 Luna Fast")

    inputText(container.querySelector<HTMLInputElement>('input[aria-label="Search models"]')!, "OpenAI")
    expect([...container.querySelectorAll('[role="group"]')].map((group) => group.getAttribute("aria-label"))).toEqual([
      "OpenAI",
    ])
    expect(container.querySelectorAll('[role="option"]')).toHaveLength(2)
  })

  it("groups provider-scoped models by provider in keyboard order", () => {
    // The catalog sorts by model name, so providers arrive interleaved.
    setHarnessModels("supercode", [
      {
        id: "supercode:anthropic/claude-sonnet-5",
        harness: "supercode",
        name: "Claude Sonnet 5",
        nativeId: "anthropic/claude-sonnet-5",
        provider: { id: "anthropic", name: "Anthropic" },
      },
      {
        id: "supercode:github-copilot/claude-sonnet-5",
        harness: "supercode",
        name: "Claude Sonnet 5",
        nativeId: "github-copilot/claude-sonnet-5",
        provider: { id: "github-copilot", name: "GitHub Copilot" },
      },
      {
        id: "supercode:anthropic/claude-opus-5",
        harness: "supercode",
        name: "Claude Opus 5",
        nativeId: "anthropic/claude-opus-5",
        provider: { id: "anthropic", name: "Anthropic" },
      },
    ])
    const onChange = vi.fn()

    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "supercode",
          model: "supercode:anthropic/claude-sonnet-5",
          values: {},
          hideSettings: true,
          onChange,
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!.click())
    expect([...container.querySelectorAll('[role="group"]')].map((group) => group.getAttribute("aria-label"))).toEqual([
      "Anthropic",
      "GitHub Copilot",
    ])
    const options = [...container.querySelectorAll<HTMLButtonElement>('[role="option"]')]
    expect(options.map((option) => option.getAttribute("aria-label"))).toEqual([
      "Claude Sonnet 5, Anthropic",
      "Claude Opus 5, Anthropic",
      "Claude Sonnet 5, GitHub Copilot",
    ])
    // The next row down is the next visible row, not the next catalog entry.
    options[0].focus()
    keyDown(options[0], "ArrowDown")
    keyDown(options[0], "Enter")
    expect(onChange).toHaveBeenCalledWith("supercode", "supercode:anthropic/claude-opus-5")
  })

  it("names the source of same-name favorites from different providers", () => {
    setHarnessModels("claude", [
      {
        id: "claude:auto",
        harness: "claude",
        name: "Auto",
        nativeId: "auto",
      },
      {
        id: "claude:muse-spark-1.3",
        harness: "claude",
        name: "Muse Spark 1.3",
        nativeId: "muse-spark-1.3",
      },
    ])
    setHarnessModels("supercode", [
      {
        id: "supercode:acme/muse-spark-1.3",
        harness: "supercode",
        name: "Muse Spark 1.3",
        nativeId: "acme/muse-spark-1.3",
        provider: { id: "acme", name: "Acme Cloud" },
      },
    ])
    localStorage.setItem(
      "supercode.favoriteModels",
      JSON.stringify(["claude:auto", "claude:muse-spark-1.3", "supercode:acme/muse-spark-1.3"]),
    )

    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:auto",
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    act(() => trigger.click())
    const modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    hover(modelRow)
    const favoritesTab = container.querySelector<HTMLButtonElement>('[role="tab"][aria-label="Favorites"]')!
    act(() => favoritesTab.click())

    const options = [...container.querySelectorAll('[role="option"]')].map((option) =>
      option.getAttribute("aria-label"),
    )
    expect(options).toEqual(["Auto, Claude Code", "Muse Spark 1.3, Claude Code", "Muse Spark 1.3, Acme Cloud"])
  })

  it("can move effort into a dedicated composer control", () => {
    setHarnessModels("claude", [
      {
        id: "claude:sonnet-5",
        harness: "claude",
        name: "Sonnet 5",
        nativeId: "sonnet-5",
        settings: [
          {
            id: "effort",
            label: "Reasoning",
            kind: "select",
            value: "high",
            options: [
              { value: "xhigh", label: "Extra High" },
              { value: "high", label: "High" },
              { value: "medium", label: "Medium" },
              { value: "low", label: "Low" },
            ],
          },
        ],
      },
    ])
    const onSettingsChange = vi.fn()
    act(() =>
      root.render(
        createElement(
          "div",
          null,
          createElement(ModelPicker, {
            harness: "claude",
            model: "claude:sonnet-5",
            values: { effort: "high" },
            hideSettings: true,
            onChange: vi.fn(),
            onSettingsChange,
          }),
          createElement(ModelControlPills, {
            harness: "claude",
            model: "claude:sonnet-5",
            values: { effort: "high" },
            onSettingsChange,
          }),
        ),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-label="Claude Code Sonnet 5"]')!
    expect(modelTrigger.textContent).toBe("Sonnet 5")
    act(() => modelTrigger.click())
    expect(
      [...container.querySelectorAll<HTMLButtonElement>("button")].some((button) =>
        button.textContent?.startsWith("Effort"),
      ),
    ).toBe(false)

    const effortTrigger = container.querySelector<HTMLButtonElement>('button[aria-label="Effort: High"]')!
    expect(effortTrigger.textContent).toBe("High")
    expect(effortTrigger.querySelector("svg")).not.toBeNull()
    act(() => effortTrigger.click())
    const effortMenu = container.querySelector<HTMLElement>('[role="menu"][aria-label="Effort"]')!
    expect(effortMenu).not.toBeNull()
    keyDown(effortMenu, "ArrowUp")
    keyDown(effortMenu, "Enter")
    expect(onSettingsChange).toHaveBeenCalledWith({ effort: "xhigh" })
  })

  it("opens the model list with no intermediate menu when settings live beside the picker", () => {
    setHarnessModels("claude", [
      {
        id: "claude:sonnet-5",
        harness: "claude",
        name: "Sonnet 5",
        nativeId: "sonnet-5",
        settings: [
          {
            id: "fast",
            label: "Fast",
            kind: "toggle",
            value: "false",
            options: [
              { value: "false", label: "Off" },
              { value: "true", label: "On" },
            ],
          },
        ],
      },
    ])
    const onSettingsChange = vi.fn()
    act(() =>
      root.render(
        createElement(
          "div",
          null,
          createElement(ModelPicker, {
            harness: "claude",
            model: "claude:sonnet-5",
            values: { fast: "false" },
            hideSettings: true,
            onChange: vi.fn(),
            onSettingsChange,
          }),
          createElement(ModelControlPills, {
            harness: "claude",
            model: "claude:sonnet-5",
            values: { fast: "false" },
            onSettingsChange,
          }),
        ),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!
    act(() => modelTrigger.click())
    expect(container.querySelector('[role="menu"]')).toBeNull()
    expect(container.querySelector('[role="dialog"][aria-label="Models"]')).not.toBeNull()

    const fastPill = container.querySelector<HTMLButtonElement>('button[aria-label="Fast: Off"]')!
    expect(fastPill.getAttribute("aria-pressed")).toBe("false")
    act(() => fastPill.click())
    expect(onSettingsChange).toHaveBeenCalledWith({ fast: "true" })
  })

  it("focuses the model search when the models submenu opens", async () => {
    setHarnessModels("claude", [
      {
        id: "claude:sonnet-5",
        harness: "claude",
        name: "Sonnet 5",
        nativeId: "sonnet-5",
        settings: [],
      },
    ])
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:sonnet-5",
          values: {},
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    act(() => modelTrigger.click())
    const modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    hover(modelRow)

    // Focus is deferred one frame so the popover is on screen first.
    await act(() => new Promise((resolve) => requestAnimationFrame(resolve)))

    const search = container.querySelector<HTMLInputElement>('input[aria-label="Search models"]')!
    expect(document.activeElement).toBe(search)
  })

  it("renders a variant effort setting as a beside-picker pill", () => {
    setHarnessModels("supercode", [
      {
        id: "supercode:some-cloud/spark-1",
        harness: "supercode",
        name: "Spark 1",
        nativeId: "some-cloud/spark-1",
        provider: { id: "some-cloud", name: "Some Cloud" },
        settings: [
          {
            id: "variant",
            label: "Variant",
            kind: "select",
            value: "high",
            options: [
              { value: "low", label: "Low" },
              { value: "medium", label: "Medium" },
              { value: "high", label: "High" },
              { value: "xhigh", label: "Extra High" },
            ],
          },
        ],
      },
    ])
    act(() =>
      root.render(
        createElement(ModelControlPills, {
          harness: "supercode",
          model: "supercode:some-cloud/spark-1",
          values: { variant: "high" },
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const variantPill = container.querySelector<HTMLButtonElement>('button[aria-label="Variant: High"]')!
    expect(variantPill.textContent).toBe("High")
    act(() => variantPill.click())
    expect(container.querySelector('[role="menu"][aria-label="Variant"]')).not.toBeNull()
  })

  it.each(["supercode", "codex"] as const)("shows an effort icon for %s thinking levels", (harness) => {
    const model = `${harness}:gpt-5.4-mini`
    setHarnessModels(harness, [
      {
        id: model,
        harness,
        name: "GPT-5.4 mini",
        nativeId: "gpt-5.4-mini",
        settings: [
          {
            id: "thinking",
            label: "Thinking",
            kind: "select",
            value: "xhigh",
            options: [
              { value: "high", label: "High" },
              { value: "xhigh", label: "Extra High" },
            ],
          },
        ],
      },
    ])

    act(() =>
      root.render(
        createElement(ModelControlPills, {
          harness,
          model,
          values: { thinking: "xhigh" },
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const effortPill = container.querySelector<HTMLButtonElement>('button[aria-label="Thinking: Extra High"]')!
    expect(effortPill.textContent).toBe("Extra High")
    expect(effortPill.querySelectorAll("svg")).toHaveLength(2)
  })

  it("shows a speed icon on the service-tier pill", () => {
    setHarnessModels("codex", [
      {
        id: "codex:gpt-5.6-luna",
        harness: "codex",
        name: "GPT-5.6 Luna",
        nativeId: "gpt-5.6-luna",
        settings: [
          {
            id: "serviceTier",
            label: "Service Tier",
            kind: "select",
            value: "default",
            options: [
              { value: "default", label: "Standard" },
              { value: "fast", label: "Fast" },
            ],
          },
        ],
      },
    ])

    act(() =>
      root.render(
        createElement(ModelControlPills, {
          harness: "codex",
          model: "codex:gpt-5.6-luna",
          values: { serviceTier: "default" },
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const serviceTierPill = container.querySelector<HTMLButtonElement>('button[aria-label="Service Tier: Standard"]')!
    expect(serviceTierPill.textContent).toBe("Standard")
    expect(serviceTierPill.querySelectorAll("svg")).toHaveLength(2)
  })

  it.each([
    {
      harness: "codex" as const,
      modelId: "codex:gpt-5.6",
      settingId: "reasoningEffort",
      settingLabel: "Reasoning",
      values: { reasoningEffort: "high" },
    },
    {
      harness: "supercode" as const,
      modelId: "supercode:spark/spark-1",
      settingId: "variant",
      settingLabel: "Variant",
      values: { variant: "high" },
    },
    {
      harness: "claude" as const,
      modelId: "claude:opus",
      settingId: "effort",
      settingLabel: "Effort",
      values: { effort: "high" },
    },
  ])("shimmers max and ultra effort options for $harness", ({ harness, modelId, settingId, settingLabel, values }) => {
    const effortOptions = [
      { value: "low", label: "Low" },
      { value: "high", label: "High" },
      { value: "max", label: "Max" },
      { value: "ultra", label: "Ultra" },
    ]
    setHarnessModels(harness, [
      {
        id: modelId,
        harness,
        name: "Test model",
        nativeId: modelId.split(":")[1] ?? modelId,
        settings: [
          {
            id: settingId,
            label: settingLabel,
            kind: "select",
            value: "high",
            options: effortOptions,
          },
        ],
      },
    ])

    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness,
          model: modelId,
          values,
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    act(() => container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')?.click())
    const effortRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith(settingLabel),
    )!
    hover(effortRow)

    expect(container.querySelectorAll('[data-effort-tone="max"]')).toHaveLength(1)
    expect(container.querySelectorAll('[data-effort-tone="ultra"]')).toHaveLength(1)
    expect(container.querySelector('[data-effort-tone="max"] .codex-effort-tile')).not.toBeNull()
    if (harness === "codex") {
      expect(container.querySelectorAll('[data-effort-tone="max"] .codex-effort-tile')).toHaveLength(160)
      const filledTiles = container.querySelectorAll('[data-effort-tone="max"] .codex-effort-tile--filled')
      expect(filledTiles.length).toBeGreaterThanOrEqual(96)
      expect(filledTiles.length).toBeLessThanOrEqual(112)
    }
    const high = [...container.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]')].find(
      (button) => button.textContent === "High",
    )!
    expect(high.classList.contains("codex-effort-option")).toBe(false)
  })

  it("groups the service tier inside the effort popover", () => {
    setHarnessModels("codex", [
      {
        id: "codex:gpt-5.6-sol",
        harness: "codex",
        name: "GPT-5.6 Sol",
        nativeId: "gpt-5.6-sol",
        settings: [
          {
            id: "reasoningEffort",
            label: "Reasoning",
            kind: "select",
            value: "high",
            options: [
              { value: "high", label: "High" },
              { value: "xhigh", label: "Extra High" },
            ],
          },
          {
            id: "serviceTier",
            label: "Service Tier",
            kind: "select",
            value: "default",
            options: [
              { value: "default", label: "Standard" },
              { value: "fast", label: "Fast" },
            ],
          },
        ],
      },
    ])
    const onSettingsChange = vi.fn()

    act(() =>
      root.render(
        createElement(ModelControlPills, {
          harness: "codex",
          model: "codex:gpt-5.6-sol",
          values: { reasoningEffort: "high", serviceTier: "default" },
          onSettingsChange,
        }),
      ),
    )

    expect(container.querySelector('button[aria-label="Service Tier: Standard"]')).toBeNull()
    const effortPill = container.querySelector<HTMLButtonElement>('button[aria-label="Reasoning: High"]')!
    act(() => effortPill.click())

    const menu = container.querySelector<HTMLElement>('[role="menu"][aria-label="Reasoning and Service Tier"]')!
    expect(menu.querySelector('[role="separator"]')).not.toBeNull()
    expect(menu.querySelector('[role="group"][aria-label="Reasoning"]')).not.toBeNull()
    const serviceTierGroup = menu.querySelector<HTMLElement>('[role="group"][aria-label="Service Tier"]')!
    expect(serviceTierGroup.textContent).toContain("Standard")
    expect(serviceTierGroup.textContent).toContain("Fast")

    const fast = [...serviceTierGroup.querySelectorAll("button")].find((button) => button.textContent === "Fast")!
    act(() => fast.click())
    expect(onSettingsChange).toHaveBeenCalledWith({
      reasoningEffort: "high",
      serviceTier: "fast",
    })
  })

  it("groups fast mode inside the effort popover", () => {
    setHarnessModels("claude", [
      {
        id: "claude:opus-5",
        harness: "claude",
        name: "Opus 5",
        nativeId: "claude-opus-5",
        settings: [
          {
            id: "effort",
            label: "Reasoning",
            kind: "select",
            value: "high",
            options: [
              { value: "medium", label: "Medium" },
              { value: "high", label: "High" },
            ],
          },
          {
            id: "fast",
            label: "Fast",
            kind: "toggle",
            value: "false",
            options: [
              { value: "false", label: "Off" },
              { value: "true", label: "On" },
            ],
          },
        ],
      },
    ])
    const onSettingsChange = vi.fn()

    act(() =>
      root.render(
        createElement(ModelControlPills, {
          harness: "claude",
          model: "claude:opus-5",
          values: { effort: "high", fast: "false" },
          onSettingsChange,
        }),
      ),
    )

    expect(container.querySelector('button[aria-label="Fast: Off"]')).toBeNull()
    const effortPill = container.querySelector<HTMLButtonElement>('button[aria-label="Effort: High"]')!
    act(() => effortPill.click())

    const menu = container.querySelector<HTMLElement>('[role="menu"][aria-label="Effort and Fast"]')!
    const fastGroup = menu.querySelector<HTMLElement>('[role="group"][aria-label="Fast"]')!
    expect(fastGroup.textContent).toContain("Off")
    expect(fastGroup.textContent).toContain("On")

    const on = [...fastGroup.querySelectorAll("button")].find((button) => button.textContent === "On")!
    act(() => on.click())
    expect(onSettingsChange).toHaveBeenCalledWith({
      effort: "high",
      fast: "true",
    })
  })

  it("opens the model list directly when settings live beside the picker", async () => {
    setHarnessModels("claude", [
      {
        id: "claude:sonnet-5",
        harness: "claude",
        name: "Sonnet 5",
        nativeId: "sonnet-5",
        settings: [
          {
            id: "fast",
            label: "Fast",
            kind: "toggle",
            value: "false",
            options: [
              { value: "false", label: "Off" },
              { value: "true", label: "On" },
            ],
          },
        ],
      },
    ])
    const onChange = vi.fn()
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:sonnet-5",
          values: { fast: "false" },
          hideSettings: true,
          onChange,
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!
    act(() => modelTrigger.click())
    expect(container.querySelector('[role="menu"]')).toBeNull()
    const flyout = container.querySelector<HTMLElement>('[role="dialog"][aria-label="Models"]')!
    expect(flyout).not.toBeNull()
    expect(flyout.textContent).toContain("Sonnet 5")

    // Search takes focus once the flyout is on screen.
    await act(() => new Promise((resolve) => requestAnimationFrame(resolve)))
    expect(document.activeElement).toBe(flyout.querySelector('input[aria-label="Search models"]'))

    const selected = flyout.querySelector<HTMLButtonElement>('[role="option"][aria-selected="true"]')!
    act(() => selected.click())
    expect(onChange).toHaveBeenCalledWith("claude", "claude:sonnet-5")
  })

  it("picks the highlighted model on Enter even when focus sits on another row", () => {
    setHarnessModels("claude", [
      {
        id: "claude:first",
        harness: "claude",
        name: "First",
        nativeId: "first",
      },
      {
        id: "claude:second",
        harness: "claude",
        name: "Second",
        nativeId: "second",
      },
    ])
    const onChange = vi.fn()
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:first",
          values: {},
          hideSettings: true,
          onChange,
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!
    act(() => modelTrigger.click())
    const options = [...container.querySelectorAll<HTMLButtonElement>('[role="option"]')]
    expect(options).toHaveLength(2)
    // Focus stays on the first row while arrows move the highlight.
    options[0].focus()
    keyDown(options[0], "ArrowDown")
    keyDown(options[0], "Enter")
    expect(onChange).toHaveBeenCalledTimes(1)
    expect(onChange).toHaveBeenCalledWith("claude", "claude:second")
  })

  it("leaves favorite toggles to native activation on Enter", () => {
    setHarnessModels("claude", [
      {
        id: "claude:first",
        harness: "claude",
        name: "First",
        nativeId: "first",
      },
      {
        id: "claude:second",
        harness: "claude",
        name: "Second",
        nativeId: "second",
      },
    ])
    const onChange = vi.fn()
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:first",
          values: {},
          hideSettings: true,
          onChange,
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const modelTrigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!
    act(() => modelTrigger.click())
    const star = container.querySelector<HTMLButtonElement>('button[aria-label="Add to favorites"]')!
    star.focus()
    keyDown(star, "Enter")
    // No model pick hijacks the favorite toggle (native click owns it).
    expect(onChange).not.toHaveBeenCalled()
  })

  it("returns to the selected model's harness when reopened", () => {
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:sonnet-5",
          values: { effort: "high" },
          onChange: vi.fn(),
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    act(() => trigger.click())
    let modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    hover(modelRow)

    const codexTab = container.querySelector<HTMLButtonElement>('[role="tab"][aria-label="Codex"]')!
    act(() => codexTab.click())
    expect(codexTab.getAttribute("aria-selected")).toBe("true")

    act(() => trigger.click())
    act(() => trigger.click())
    modelRow = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.startsWith("Model"),
    )!
    hover(modelRow)

    expect(container.querySelector('[role="tab"][aria-label="Claude Code"]')?.getAttribute("aria-selected")).toBe(
      "true",
    )
  })

  it("quick-switches between recently used models on right-click", () => {
    setHarnessModels("codex", [
      {
        id: "codex:gpt-5.6-sol",
        harness: "codex",
        name: "GPT-5.6 Sol",
        nativeId: "gpt-5.6-sol",
      },
    ])
    saveRecentModelChoice("claude", "claude:opus-5")
    saveRecentModelChoice("codex", "codex:gpt-5.6-sol")
    const onChange = vi.fn()
    act(() =>
      root.render(
        createElement(ModelPicker, {
          harness: "claude",
          model: "claude:sonnet-5",
          values: { effort: "high" },
          hotkeys: true,
          onChange,
          onSettingsChange: vi.fn(),
        }),
      ),
    )

    const trigger = container.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!
    contextMenu(trigger)

    const recentMenu = container.querySelector<HTMLElement>('[role="menu"][aria-label="Recently used models"]')!
    expect(recentMenu.dataset.anchorElement).toBe("true")
    expect(recentMenu.dataset.side).toBe("top")
    const recentItems = [...recentMenu.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]')]
    expect(recentItems).toHaveLength(3)
    const codexModel = recentItems.find((item) => item.textContent?.includes("GPT-5.6"))!
    const claudeModel = recentItems.find((item) => item.textContent?.includes("Opus 5"))!
    const currentModel = recentItems.find((item) => item.textContent?.includes("Sonnet 5"))!
    expect(codexModel.textContent).toContain("Codex")
    expect(codexModel.querySelector("img")).not.toBeNull()

    // The composer can retain focus after opening its toolbar menu. Recent
    // model navigation still needs to own these keys in that state.
    trigger.focus()
    expect(currentModel.className).toContain("bg-selection")
    keyDown(trigger, "ArrowUp")
    expect(claudeModel.className).toContain("bg-selection")
    keyDown(trigger, "ArrowDown")
    expect(currentModel.className).toContain("bg-selection")
    keyDown(trigger, "ArrowDown")
    expect(codexModel.className).toContain("bg-selection")

    keyDown(trigger, "Enter")
    expect(onChange).toHaveBeenCalledWith("codex", "codex:gpt-5.6-sol")
    expect(container.querySelector('[role="menu"][aria-label="Recently used models"]')).toBeNull()

    act(() => {
      window.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: ".",
          code: "Period",
          metaKey: true,
          bubbles: true,
        }),
      )
    })
    expect(container.querySelector('[role="menu"][aria-label="Recently used models"]')).not.toBeNull()
    expect(container.querySelector('[role="menu"][aria-label="Model and settings"]')).toBeNull()
  })
})

describe("modelSourceLabel", () => {
  it("names a server-catalog model by its configured provider only", () => {
    expect(modelSourceLabel({ harness: "supercode", provider: { id: "varco", name: "Varco" } })).toBe("Varco")
  })

  it("keeps the harness prefix for other harnesses", () => {
    expect(modelSourceLabel({ harness: "codex", provider: { id: "x", name: "X" } })).toBe("Codex · X")
  })
})
