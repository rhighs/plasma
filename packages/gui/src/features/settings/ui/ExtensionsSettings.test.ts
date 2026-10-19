// @vitest-environment happy-dom
import type { ExtensionEntry } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => path,
  invoke: vi.fn().mockResolvedValue(undefined),
}))

import { ExtensionsSettings } from "./ExtensionsSettings"

const demo: ExtensionEntry = {
  id: "acme.demo",
  name: "Demo",
  version: "1.0.0",
  description: "Demo pack",
  status: "disabled",
  enabled: false,
  pinned: false,
  requested: ["network"],
  grants: [],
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

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))))
const button = (text: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent?.includes(text)) as HTMLButtonElement

const mount = async (over: Record<string, unknown> = {}) => {
  const transport = {
    connect: vi.fn(async () => "connected"),
    extensions: vi.fn(async () => [demo]),
    setExtensionEnabled: vi.fn(async (_id: string, enabled: boolean) => ({
      ...demo,
      enabled,
      status: enabled ? "needs-grant" : "disabled",
    })),
    setExtensionGrant: vi.fn(async () => ({ ...demo, enabled: true, grants: ["network"], status: "active" })),
    uninstallExtension: vi.fn(async () => undefined),
    ...over,
  }
  await act(async () => root.render(createElement(ExtensionsSettings, { transport: transport as never })))
  await flush()
  return transport
}

describe("ExtensionsSettings", () => {
  it("lists installed extensions with status and requested permissions", async () => {
    await mount()
    expect(host.textContent).toContain("Demo")
    expect(host.textContent).toContain("acme.demo · Disabled")
    expect(host.textContent).toContain("network")
  })

  it("enables an extension and shows the server's resulting status", async () => {
    const transport = await mount()
    await act(async () => button("Enable").click())
    await flush()
    expect(transport.setExtensionEnabled).toHaveBeenCalledWith("acme.demo", true)
    expect(host.textContent).toContain("Needs permissions")
    expect(button("Disable")).toBeTruthy()
  })

  it("grants a requested permission from its checkbox", async () => {
    const transport = await mount()
    const box = host.querySelector<HTMLInputElement>('input[type="checkbox"]')!
    await act(async () => box.click())
    await flush()
    expect(transport.setExtensionGrant).toHaveBeenCalledWith("acme.demo", "network", true)
    expect(host.textContent).toContain("Active")
  })

  it("uninstalls only after a second confirming click", async () => {
    const transport = await mount()
    await act(async () => button("Uninstall").click())
    expect(transport.uninstallExtension).not.toHaveBeenCalled()
    await act(async () => button("Confirm uninstall").click())
    await flush()
    expect(transport.uninstallExtension).toHaveBeenCalledWith("acme.demo")
    expect(host.textContent).toContain("No extensions installed")
  })

  it("shows a rejected change instead of hiding it", async () => {
    await mount({
      setExtensionEnabled: vi.fn(async () => {
        throw new Error("Extension not found: acme.demo")
      }),
    })
    await act(async () => button("Enable").click())
    await flush()
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Extension not found: acme.demo")
  })

  it("says so when the server is unreachable", async () => {
    await mount({ connect: vi.fn(async () => "offline") })
    expect(host.textContent).toContain("Extensions unavailable")
  })
})
