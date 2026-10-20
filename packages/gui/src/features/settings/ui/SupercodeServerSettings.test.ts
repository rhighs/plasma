// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { SupercodeServerSettings } from "./SupercodeServerSettings"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

const summary = {
  model: { providerID: "custom", id: "chat" },
  modelSource: "configured" as const,
  globalModel: { providerID: "custom", id: "chat" },
  globalDiffers: false,
  tiers: [
    {
      tier: "strong" as const,
      model: { providerID: "custom", id: "chat" },
      globalModel: { providerID: "custom", id: "chat" },
      globalDiffers: false,
    },
  ],
  agents: [
    {
      id: "helper",
      model: { providerID: "custom", id: "chat" },
      globalModel: { providerID: "custom", id: "chat" },
      globalDiffers: false,
    },
  ],
}
const catalog = {
  providers: [{ id: "custom", name: "Custom", models: ["chat", "fast"] }],
  models: [
    { id: "chat", providerID: "custom", name: "Chat", variants: [] },
    { id: "fast", providerID: "custom", name: "Fast", variants: ["deep"] },
  ],
  defaultModel: { providerID: "custom", id: "fast" },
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

const trigger = (label: string) => host.querySelector<HTMLButtonElement>(`[aria-label^="${label}:"]`)!
const choose = async (label: string, text: string) => {
  await act(async () => trigger(label).click())
  await act(async () =>
    [...document.body.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((o) => o.textContent?.includes(text))
      ?.click(),
  )
}

function transport(
  overrides: Partial<Pick<SupercodeTransport, "connect" | "settings" | "catalog" | "updateSettings">> = {},
) {
  return {
    connect: async () => "connected" as const,
    settings: async () => summary,
    catalog: async () => catalog,
    updateSettings: vi.fn(async () => undefined),
    ...overrides,
  }
}

describe("Supercode safe server settings", () => {
  beforeEach(() => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        disconnect() {}
      },
    )
  })

  it("loads for the selected location, cancels drafts and saves only changed global model fields", async () => {
    const client = transport()
    const settings = vi.spyOn(client, "settings")
    await act(async () =>
      root.render(createElement(SupercodeServerSettings, { directory: "/project", transport: client })),
    )
    expect(settings).toHaveBeenCalledWith("/project")
    await choose("Global default model", "Fast · deep")
    expect(host.textContent).toContain("custom/chat (configured)")
    await act(async () => [...host.querySelectorAll("button")].find((item) => item.textContent === "Cancel")?.click())
    expect(trigger("Global default model").getAttribute("aria-label")).toContain("Chat · Custom")
    await choose("Global default model", "Fast · deep")
    await act(async () => [...host.querySelectorAll("button")].find((item) => item.textContent === "Save")?.click())
    expect(client.updateSettings).toHaveBeenCalledWith({ model: { providerID: "custom", id: "fast", variant: "deep" } })
  })

  it("preserves the draft and exposes the error when a write fails", async () => {
    const client = transport({
      updateSettings: vi.fn(async () => {
        throw new Error("Server rejected update")
      }),
    })
    await act(async () =>
      root.render(createElement(SupercodeServerSettings, { directory: "/project", transport: client })),
    )
    await choose("Global default model", "Fast · Custom")
    await act(async () => [...host.querySelectorAll("button")].find((item) => item.textContent === "Save")?.click())
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Server rejected update")
    expect(trigger("Global default model").getAttribute("aria-label")).toContain("Fast · Custom")
  })

  it("never presents stale results from a prior location after switching projects", async () => {
    let finish: ((value: typeof summary) => void) | undefined
    const client = transport({
      settings: (directory) =>
        directory === "/old"
          ? new Promise((resolve) => {
              finish = resolve
            })
          : Promise.resolve(summary),
    })
    await act(async () => root.render(createElement(SupercodeServerSettings, { directory: "/old", transport: client })))
    await act(async () => root.render(createElement(SupercodeServerSettings, { directory: "/new", transport: client })))
    await act(async () => finish?.({ ...summary, model: { providerID: "other", id: "stale" } }))
    expect(host.textContent).toContain("custom/chat (configured)")
    expect(host.textContent).not.toContain("other/stale")
  })

  it("reports a disconnected server and offers refresh without rendering a stale settings summary", async () => {
    const client = transport({ connect: async () => "unavailable" as const })
    await act(async () =>
      root.render(createElement(SupercodeServerSettings, { directory: "/project", transport: client })),
    )
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("server is unavailable")
    expect(host.querySelector('[aria-label^="Global default model:"]')).toBeNull()
    expect(host.querySelector("button")?.textContent).toBe("Refresh")
  })
})
