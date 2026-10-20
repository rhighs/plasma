// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { expect, it, vi } from "vitest"
import { McpServerPicker } from "./McpServerPicker"

it("inspects connected and unavailable Supercode rows by keyboard and mouse without picking a tag", async () => {
  const container = document.createElement("div")
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  document.body.append(container)
  const root = createRoot(container)
  const onPick = vi.fn()
  const onManage = vi.fn()
  const onRefresh = vi.fn()
  const onDismiss = vi.fn()
  const servers = [
    { name: "docs", scope: "global" as const, status: { status: "connected" as const } },
    { name: "issues", scope: "project" as const, status: { status: "needs_auth" as const, error: "PRIVATE_TOKEN" } },
    { name: "stopped", scope: "project" as const, status: { status: "disabled" as const } },
    { name: "retrying", status: { status: "pending" as const, attempt: 2 } },
    { name: "broken", status: { status: "failed" as const, error: "SECRET_HEADER" } },
  ]
  await act(async () =>
    root.render(
      createElement(McpServerPicker, {
        connections: [],
        harness: "supercode",
        claudeStatus: new Map(),
        loading: false,
        error: "",
        supercodeServers: servers,
        onRefresh,
        onPick,
        onManage,
        onDismiss,
      }),
    ),
  )
  try {
    expect(container.querySelectorAll('[role="option"]')).toHaveLength(5)
    expect(container.textContent).toContain("global")
    expect(container.textContent).toContain("project")
    const input = container.querySelector<HTMLInputElement>('[aria-label="Search MCP servers"]')!
    await act(async () => input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
    await act(async () => input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })))
    expect(container.querySelector('[role="region"][aria-label="MCP details for issues"]')?.textContent).toContain(
      "Sign in to use this server",
    )
    expect(container.textContent).not.toContain("PRIVATE_TOKEN")
    await act(async () => container.querySelectorAll<HTMLButtonElement>('[role="option"]')[4].click())
    expect(container.textContent).toContain("The connection failed")
    expect(container.textContent).not.toContain("SECRET_HEADER")
    await act(async () =>
      [...container.querySelectorAll("button")]
        .find((button) => button.textContent?.includes("Refresh status"))!
        .click(),
    )
    expect(onRefresh).toHaveBeenCalledTimes(1)
    expect(onPick).not.toHaveBeenCalled()
    await act(async () =>
      [...container.querySelectorAll("button")].find((button) => button.textContent?.includes("Manage MCP"))!.click(),
    )
    expect(onManage).toHaveBeenCalledTimes(1)
  } finally {
    await act(async () => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})

it("keeps Claude rows actionable only when available", async () => {
  const container = document.createElement("div")
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  document.body.append(container)
  const root = createRoot(container)
  const onPick = vi.fn()
  await act(async () =>
    root.render(
      createElement(McpServerPicker, {
        connections: [
          { name: "docs", provider: "claude", scope: "project", configPath: "/repo", transport: "stdio" },
          { name: "auth", provider: "claude", scope: "user", configPath: "/config", transport: "http" },
        ],
        harness: "claude",
        claudeStatus: new Map([["auth", "Needs authentication"]]),
        loading: false,
        error: "",
        onPick,
        onManage: vi.fn(),
        onDismiss: vi.fn(),
      }),
    ),
  )
  try {
    expect(container.querySelectorAll<HTMLButtonElement>('[role="option"]')[1].disabled).toBe(true)
    await act(async () => container.querySelectorAll<HTMLButtonElement>('[role="option"]')[0].click())
    expect(onPick).toHaveBeenCalledWith(expect.objectContaining({ name: "docs", provider: "claude" }))
  } finally {
    await act(async () => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  }
})
