// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { SupercodeContextInspection } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { ContextInspector } from "./ContextInspector"

const inspection: SupercodeContextInspection = {
  model: { id: "m", providerID: "p" },
  limit: { context: 200000 },
  total: 4200,
  estimated: true,
  categories: [],
  items: [
    { category: "mcp", label: "docs_search", source: "docs", tokens: 3000 },
    { category: "instructions", label: "core/instructions", tokens: 1200 },
  ],
  omitted: [
    { server: "broken", status: "failed" },
    { server: "login", status: "needs_auth" },
  ],
}

describe("ContextInspector", () => {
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

  it("lists what enters the request with sizes and provenance, and what the server left out", async () => {
    const inspect = vi.fn(async () => inspection)
    await act(async () => root.render(createElement(ContextInspector, { inspect })))
    const rows = [...container.querySelectorAll('ul[aria-label="Context contents"] li')].map((li) => li.textContent)
    expect(rows).toEqual(["docs_search · docsmcp3K", "core/instructionsinstructions1.2K"])
    expect(container.textContent).toContain("About 4.2K tokens in the next request of 200K")
    const omitted = [...container.querySelectorAll('ul[aria-label="Left out of context"] li')].map(
      (li) => li.textContent,
    )
    expect(omitted).toEqual(["brokenfailed to connect", "loginneeds authentication"])
  })

  it("shows a measuring state, then a generic failure that hides the server message", async () => {
    let reject: (cause: Error) => void = () => undefined
    const inspect = vi.fn(() => new Promise<SupercodeContextInspection>((_res, rej) => (reject = rej)))
    await act(async () => root.render(createElement(ContextInspector, { inspect })))
    expect(container.querySelector('[role="status"]')?.textContent).toBe("Measuring context…")
    await act(async () => reject(new Error("secret upstream body")))
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("Could not measure the context.")
    expect(container.textContent).not.toContain("secret")
    expect(container.querySelector('[role="status"]')).toBeNull()
  })

  it("ignores a stale response after the inspector remounts with a new source", async () => {
    let first: (value: SupercodeContextInspection) => void = () => undefined
    const slow = vi.fn(() => new Promise<SupercodeContextInspection>((res) => (first = res)))
    const fast = vi.fn(async () => ({
      ...inspection,
      items: [{ category: "tools" as const, label: "read", tokens: 10 }],
    }))
    await act(async () => root.render(createElement(ContextInspector, { inspect: slow })))
    await act(async () => root.render(createElement(ContextInspector, { inspect: fast })))
    await act(async () => first(inspection))
    expect(container.textContent).toContain("read")
    expect(container.textContent).not.toContain("docs_search")
  })
})
