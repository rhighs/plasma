// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { SupercodeContextInspection } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { ContextMeter } from "./ContextMeter"

const inspection: SupercodeContextInspection = {
  model: { id: "m", providerID: "p" },
  limit: { context: 1000 },
  total: 500,
  estimated: false,
  categories: [],
  items: [{ category: "tools", label: "read", tokens: 500 }],
  omitted: [],
}

describe("ContextMeter inspector", () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
    container = document.createElement("div")
    document.body.append(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  })

  it("loads the contents only after the user asks to inspect, without needing compaction", async () => {
    const inspect = vi.fn(async () => inspection)
    await act(async () => root.render(createElement(ContextMeter, { usage: { used: 500, window: 1000 }, inspect })))
    expect(inspect).not.toHaveBeenCalled()
    await act(async () => container.querySelector("button")?.click())
    expect(inspect).not.toHaveBeenCalled()
    const open = [...document.querySelectorAll("button")].find((b) => b.textContent === "Inspect context")
    expect(open).toBeDefined()
    await act(async () => open?.click())
    expect(inspect).toHaveBeenCalledTimes(1)
    expect(document.body.textContent).toContain("500 tokens in the next request of 1K")
    expect(document.body.textContent).not.toContain("Compact now")
  })
})
