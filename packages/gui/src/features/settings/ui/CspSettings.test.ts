// @vitest-environment happy-dom
import type { CspProvider } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { CspSettings } from "./CspSettings"

const notes: CspProvider = {
  id: "notes",
  enabled: true,
  required: false,
  command: ["bun", "./provider.ts"],
  env_keys: ["TOKEN"],
  max_tokens: 2000,
  max_items: 8,
  timeout_ms: 5000,
  state: "connected",
  items: 3,
}
const broken: CspProvider = {
  ...notes,
  id: "broken",
  env_keys: [],
  state: "failed",
  error: "spawn ENOENT",
}

let host: HTMLDivElement
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

function transport(list: CspProvider[], overrides = {}) {
  const state = { list }
  return {
    connect: async () => "connected" as const,
    csp: async () => state.list,
    updateSettings: vi.fn(async () => undefined),
    ...overrides,
  }
}

const mount = (client: ReturnType<typeof transport>) =>
  act(async () => root.render(createElement(CspSettings, { directory: "/project", transport: client })))
const button = (text: string) => [...host.querySelectorAll("button")].find((item) => item.textContent === text)!
const named = (label: string) => host.querySelector<HTMLElement>(`[aria-label="${label}"]`)!
const type = (el: HTMLInputElement, value: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value)
  el.dispatchEvent(new Event("input", { bubbles: true }))
}

describe("CspSettings", () => {
  it("lists providers with status text, command, env keys and budgets", async () => {
    await mount(transport([notes, broken]))
    expect(host.textContent).toContain("notes")
    expect(host.textContent).toContain("Connected")
    expect(host.textContent).toContain("3 items last step")
    expect(host.textContent).toContain("bun ./provider.ts")
    expect(host.textContent).toContain("env: TOKEN")
    expect(host.textContent).toContain("Max tokens (estimated)")
    expect(named("Max tokens (estimated)")).not.toBeNull()
  })

  it("shows a failed provider with its reason", async () => {
    await mount(transport([broken]))
    expect(host.textContent).toContain("Failed")
    expect(host.textContent).toContain("Last error: spawn ENOENT")
  })

  it("explains CSP when nothing is configured", async () => {
    await mount(transport([]))
    expect(host.textContent).toContain("No context providers")
    expect(host.textContent).toContain("supercode csp add <id> -- <command>")
  })

  it("sends only the changed field when toggling and editing a budget", async () => {
    const client = transport([notes])
    await mount(client)
    await act(async () => named("Enable notes").click())
    expect(client.updateSettings).toHaveBeenLastCalledWith({ csp: { providers: { notes: { enabled: false } } } })
    await act(async () => named("Require notes").click())
    expect(client.updateSettings).toHaveBeenLastCalledWith({ csp: { providers: { notes: { required: true } } } })
    const budget = named("Max items") as HTMLInputElement
    await act(async () => {
      type(budget, "12")
      budget.dispatchEvent(new FocusEvent("focusout", { bubbles: true }))
    })
    expect(client.updateSettings).toHaveBeenLastCalledWith({ csp: { providers: { notes: { max_items: 12 } } } })
  })

  it("adds a provider from an id and a command with quoted arguments", async () => {
    const client = transport([])
    await mount(client)
    expect(button("Add").disabled).toBe(true)
    await act(async () => type(named("Provider id") as HTMLInputElement, "docs"))
    await act(async () => type(named("Provider command") as HTMLInputElement, 'bun "./my provider.ts" --fast'))
    await act(async () => button("Add").click())
    expect(client.updateSettings).toHaveBeenCalledWith({
      csp: { providers: { docs: { command: ["bun", "./my provider.ts", "--fast"] } } },
    })
  })

  it("removes only after confirmation", async () => {
    const client = transport([notes])
    await mount(client)
    await act(async () => button("Remove").click())
    expect(client.updateSettings).not.toHaveBeenCalled()
    await act(async () => button("Confirm remove").click())
    expect(client.updateSettings).toHaveBeenCalledWith({ csp: { providers: { notes: null } } })
  })

  it("keeps the list and shows the error when a write fails", async () => {
    const client = transport([notes], {
      updateSettings: vi.fn(async () => {
        throw new Error("Server rejected update")
      }),
    })
    await mount(client)
    await act(async () => named("Enable notes").click())
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Server rejected update")
    expect(host.textContent).toContain("notes")
  })

  it("reports an unavailable server without listing providers", async () => {
    await mount(transport([notes], { connect: async () => "unavailable" as const }))
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("server is unavailable")
    expect(host.textContent).not.toContain("Connected")
    expect(button("Refresh")).toBeDefined()
  })
})
