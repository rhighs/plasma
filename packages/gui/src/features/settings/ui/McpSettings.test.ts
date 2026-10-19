// @vitest-environment happy-dom
import { act, createElement, StrictMode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { McpSettings } from "./McpSettings"
import { clearMcpSettingsCache } from "../model/mcpSettingsCache"

const serverMcpList = vi.hoisted(() => vi.fn())
const serverMcpAct = vi.hoisted(() => vi.fn())
const serverMcpAdd = vi.hoisted(() => vi.fn())
vi.mock("../model/supercodeMcp", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../model/supercodeMcp")>()),
  listSupercodeMcp: serverMcpList,
  actSupercodeMcp: serverMcpAct,
  addSupercodeMcp: serverMcpAdd,
}))

const invoke = vi.fn()
const ask = vi.fn(async () => true)
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}))
vi.mock("@tauri-apps/plugin-dialog", () => ({
  ask: (...args: unknown[]) => ask(...args),
}))

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  clearMcpSettingsCache()
  const storage = new Map<string, string>()
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  })
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
  invoke.mockReset()
  serverMcpList.mockReset()
  serverMcpList.mockResolvedValue([])
  serverMcpAct.mockReset()
  serverMcpAct.mockResolvedValue(undefined)
  serverMcpAdd.mockReset()
  serverMcpAdd.mockResolvedValue(undefined)
  invoke.mockImplementation(async (command: string) =>
    command === "mcp_discover"
      ? [
          {
            provider: "claude",
            name: "sentry",
            scope: "user",
            configPath: "/home/.claude.json",
            transport: "http",
          },
          {
            provider: "codex",
            name: "docs",
            scope: "user",
            configPath: "/home/.codex/config.toml",
            transport: "http",
          },
        ]
      : command === "claude_mcp_list"
        ? "sentry: https://mcp.example.com - ! Needs authentication"
        : undefined,
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  clearMcpSettingsCache()
  container.remove()
  vi.unstubAllGlobals()
})

async function selectProject(path: string) {
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label^="Switch project"]')!.click())
  expect(document.querySelector('input[placeholder="Search projects..."]')).not.toBeNull()
  await act(async () => document.querySelector<HTMLButtonElement>(`[role="dialog"] button[title="${path}"]`)!.click())
}

it("lists servers and routes sign in through Claude MCP", async () => {
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("sentry")
  expect(container.textContent).toContain("Needs authentication")
  expect(container.textContent).toContain("Codex")
  const signIn = [...container.querySelectorAll("button")].find((button) => button.textContent === "Sign in")!
  await act(async () => signIn.click())
  expect(invoke).toHaveBeenCalledWith("mcp_provider_login", {
    cwd: "/repo",
    provider: "claude",
    name: "sentry",
  })
})

it("filters connections by provider", async () => {
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const codex = [...container.querySelectorAll("button")].find((button) => button.textContent?.startsWith("Codex"))!
  await act(async () => codex.click())
  expect(container.textContent).toContain("docs")
  expect(container.textContent).not.toContain("sentry")
  const signIn = [...container.querySelectorAll("button")].find((button) => button.textContent === "Sign in")!
  await act(async () => signIn.click())
  expect(invoke).toHaveBeenCalledWith("mcp_provider_login", {
    cwd: "/repo",
    provider: "codex",
    name: "docs",
  })
})

it("shows configured rows while Claude health is still pending", async () => {
  let resolveHealth!: (output: string) => void
  const discovery = invoke.getMockImplementation()!
  invoke.mockImplementation((command: string, args: unknown) =>
    command === "claude_mcp_list"
      ? new Promise((resolve) => {
          resolveHealth = resolve
        })
      : discovery(command, args),
  )
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("docs")
  expect(container.textContent).toContain("sentry")
  expect(container.textContent).not.toContain("Checking servers…")
  await act(async () => resolveHealth("sentry: https://example.com - Needs authentication"))
  expect(container.textContent).toContain("Needs authentication")
})

it("adds a standard mcpServers entry at project scope", async () => {
  await act(async () =>
    root.render(
      createElement(McpSettings, {
        cwd: "/repo",
        recents: [{ path: "/other", openedAt: 1 }],
      }),
    ),
  )
  await selectProject("/other")
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Add MCP server"]')!.click())
  expect(document.body.textContent).toContain("Add MCP server")
  const scope = document.body.querySelector<HTMLButtonElement>('[aria-label="Scope: Local"]')!
  await act(async () => scope.click())
  const project = [...document.body.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
    (button) => button.textContent === "Project",
  )!
  await act(async () => project.click())
  const config = document.body.querySelector<HTMLTextAreaElement>("[role=dialog] textarea")!
  const json = '{"mcpServers":{"new-server":{"command":"npx","args":["example"]}}}'
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(config, json)
    config.dispatchEvent(new Event("input", { bubbles: true }))
  })
  await act(async () =>
    document.body
      .querySelector("[role=dialog] form")!
      .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
  )
  expect(invoke).toHaveBeenCalledWith("mcp_add", {
    cwd: "/other",
    provider: "claude",
    name: "",
    config: json,
    scope: "project",
  })
  expect(invoke).toHaveBeenLastCalledWith("claude_mcp_list", { cwd: "/other" })
})

it("navigates provider choices with arrow keys", async () => {
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Add MCP server"]')!.click())
  await act(async () => document.body.querySelector<HTMLButtonElement>('[aria-label="Provider: Claude Code"]')!.click())
  const list = document.body.querySelector<HTMLElement>('[role="listbox"][aria-label="Provider"]')!
  const options = list.querySelectorAll<HTMLButtonElement>('[role="option"]')
  await act(async () => list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
  expect(document.activeElement).toBe(options[0])
  await act(async () => options[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true })))
  expect(document.activeElement).toBe(options[options.length - 1])
})

it("hides Sign in when a server has no known transport", async () => {
  invoke.mockImplementation(async (command: string) =>
    command === "mcp_discover"
      ? [
          {
            provider: "claude",
            name: "unknown",
            scope: "local",
            configPath: "",
            transport: "",
          },
        ]
      : "",
  )
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("unknown")
  expect([...container.querySelectorAll("button")].some((button) => button.textContent === "Sign in")).toBe(false)
})

it("shows only configured provider chips until the filter button reveals all", async () => {
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const chips = container.querySelector('[aria-label="Filter MCP servers by provider"]')!
  expect(chips.textContent).toContain("Codex")
  expect(chips.textContent).not.toContain("Claude Desktop")
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Show all providers"]')!.click())
  expect(chips.textContent).toContain("Claude Desktop")
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Show available providers"]')!.click())
  expect(chips.textContent).not.toContain("Claude Desktop")
})

it("ignores discovery from a previous project after cwd changes", async () => {
  let resolveOld!: (connections: unknown[]) => void
  invoke.mockImplementation((command: string, args: { cwd: string }) => {
    if (command === "claude_mcp_list") return Promise.resolve("")
    if (args.cwd === "/old")
      return new Promise((resolve) => {
        resolveOld = resolve
      })
    return Promise.resolve([
      {
        provider: "codex",
        name: "new-project",
        scope: "project",
        configPath: "/new/.codex/mcp.json",
        transport: "stdio",
      },
    ])
  })
  await act(async () => root.render(createElement(McpSettings, { cwd: "/old" })))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/new" })))
  expect(container.textContent).toContain("new-project")
  await act(async () =>
    resolveOld([
      {
        provider: "codex",
        name: "old-project",
        scope: "project",
        configPath: "/old/.codex/mcp.json",
        transport: "stdio",
      },
    ]),
  )
  expect(container.textContent).toContain("new-project")
  expect(container.textContent).not.toContain("old-project")
})

it("reuses the loaded list when returning to the page and reloads on Refresh", async () => {
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(invoke).toHaveBeenCalledTimes(2)
  await act(async () => root.render(null))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("sentry")
  expect(container.textContent).not.toContain("Checking servers…")
  expect(invoke).toHaveBeenCalledTimes(2)

  invoke.mockImplementation(async (command: string) =>
    command === "mcp_discover"
      ? [
          {
            provider: "codex",
            name: "updated",
            scope: "project",
            configPath: "/repo/.codex/mcp.json",
            transport: "stdio",
          },
        ]
      : "",
  )
  const refresh = [...container.querySelectorAll("button")].find((button) => button.textContent === "Refresh")!
  await act(async () => refresh.click())
  expect(invoke).toHaveBeenCalledTimes(4)
  expect(container.textContent).toContain("updated")
  expect(container.textContent).not.toContain("sentry")

  await act(async () => root.render(null))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("updated")
  expect(container.textContent).not.toContain("Checking servers…")
  expect(invoke).toHaveBeenCalledTimes(4)
})

it("shares the first request across StrictMode and navigation while loading", async () => {
  let resolveDiscovery!: (connections: unknown[]) => void
  let resolveHealth!: (output: string) => void
  invoke.mockImplementation((command: string) =>
    command === "mcp_discover"
      ? new Promise((resolve) => {
          resolveDiscovery = resolve
        })
      : new Promise((resolve) => {
          resolveHealth = resolve
        }),
  )
  const page = () => createElement(StrictMode, null, createElement(McpSettings, { cwd: "/repo" }))
  await act(async () => root.render(page()))
  expect(invoke).toHaveBeenCalledTimes(1)
  await act(async () => root.render(null))
  await act(async () => root.render(page()))
  expect(invoke).toHaveBeenCalledTimes(1)
  await act(async () => resolveDiscovery([]))
  expect(invoke).toHaveBeenCalledTimes(2)
  await act(async () => root.render(null))
  await act(async () => root.render(page()))
  expect(invoke).toHaveBeenCalledTimes(2)
  await act(async () => resolveHealth("remote: https://mcp.example.com - Connected"))
  expect(container.textContent).toContain("remote")
  expect(container.textContent).toContain("Connected")
  expect(container.textContent).not.toContain("Checking servers…")
})

it("caches an empty list until manually refreshed", async () => {
  invoke.mockImplementation(async (command: string) => (command === "mcp_discover" ? [] : ""))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  await act(async () => root.render(null))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("No MCP servers configured")
  expect(container.textContent).not.toContain("Checking servers…")
  expect(invoke).toHaveBeenCalledTimes(2)
})

it("caches discovery failures and lets Refresh retry", async () => {
  invoke.mockRejectedValueOnce(new Error("Discovery failed"))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  await act(async () => root.render(null))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(container.textContent).toContain("Discovery failed")
  expect(invoke).toHaveBeenCalledTimes(1)
  const refresh = [...container.querySelectorAll("button")].find((button) => button.textContent === "Refresh")!
  await act(async () => refresh.click())
  expect(container.textContent).toContain("sentry")
  expect(container.textContent).not.toContain("Discovery failed")
  expect(invoke).toHaveBeenCalledTimes(3)
})

it("uses the shared project picker and caches each project's list", async () => {
  invoke.mockImplementation(async (command: string, args: { cwd: string }) =>
    command === "mcp_discover"
      ? [
          {
            provider: "codex",
            name: `${args.cwd.slice(1)}-server`,
            scope: "project",
            configPath: `${args.cwd}/.codex/mcp.json`,
            transport: "stdio",
          },
        ]
      : "",
  )
  await act(async () =>
    root.render(
      createElement(McpSettings, {
        cwd: "/repo",
        recents: [{ path: "/other", openedAt: 1 }],
      }),
    ),
  )
  expect(container.textContent).toContain("repo-server")
  await selectProject("/other")
  expect(container.textContent).toContain("other-server")
  expect(container.textContent).not.toContain("repo-server")
  expect(invoke).toHaveBeenCalledWith("mcp_discover", { cwd: "/other" })
  expect(invoke).toHaveBeenCalledWith("claude_mcp_list", { cwd: "/other" })
  expect(invoke).toHaveBeenCalledTimes(4)
  await selectProject("/repo")
  expect(container.textContent).toContain("repo-server")
  expect(container.textContent).not.toContain("Checking servers…")
  expect(invoke).toHaveBeenCalledTimes(4)
  await selectProject("/other")
  const refresh = [...container.querySelectorAll("button")].find((button) => button.textContent === "Refresh")!
  await act(async () => refresh.click())
  expect(invoke).toHaveBeenCalledTimes(6)
  expect(invoke).toHaveBeenLastCalledWith("claude_mcp_list", { cwd: "/other" })
})

it("shows server MCP scope and status separately from local providers, without credential prefill or mutation", async () => {
  serverMcpList.mockResolvedValue([
    { name: "remote-docs", scope: "global", status: { status: "connected" } },
    { name: "project-auth", scope: "project", status: { status: "needs_auth", error: "PRIVATE_TOKEN" } },
    { name: "project-failed", status: { status: "failed", error: "SECRET_HEADER" } },
  ])
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  expect(serverMcpList).toHaveBeenCalledWith("/repo")
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  expect(section.textContent).toContain("remote-docs")
  expect(section.textContent).toContain("global")
  expect(section.textContent).toContain("Needs authentication")
  await act(async () => section.querySelectorAll("summary")[1].click())
  expect(section.textContent).toContain("Execution machine unknown")
  expect(section.textContent).not.toContain("PRIVATE_TOKEN")
  expect(section.textContent).not.toContain("SECRET_HEADER")
  expect(section.textContent).toContain("supercode mcp auth")
  expect(invoke).not.toHaveBeenCalledWith("mcp_add", expect.anything())
  expect(invoke).not.toHaveBeenCalledWith("mcp_provider_login", expect.anything())
})

it("refreshes Supercode after a server switch and keeps connection failure distinct from empty results", async () => {
  serverMcpList.mockResolvedValueOnce([{ name: "old", status: { status: "connected" } }])
  serverMcpList.mockRejectedValueOnce(new Error("PRIVATE_ENDPOINT"))
  serverMcpList.mockResolvedValueOnce([{ name: "new", status: { status: "disabled" } }])
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  expect(section.textContent).toContain("old")
  await act(async () => window.dispatchEvent(new Event("supercode:server-connection-change")))
  expect(section.textContent).not.toContain("old")
  expect(section.textContent).not.toContain("PRIVATE_ENDPOINT")
  expect(section.textContent).toContain("status unavailable")
  await act(async () =>
    [...section.querySelectorAll("button")]
      .find((button) => button.textContent?.includes("Refresh Supercode"))!
      .click(),
  )
  expect(section.textContent).toContain("new")
  expect(section.textContent).not.toContain("No Supercode MCP servers configured")
})

it("does not show an old Supercode response after changing projects", async () => {
  let finishOld!: (value: unknown[]) => void
  serverMcpList.mockImplementation((cwd: string) =>
    cwd === "/old"
      ? new Promise((resolve) => {
          finishOld = resolve
        })
      : Promise.resolve([{ name: "new-location", scope: "project", status: { status: "connected" } }]),
  )
  await act(async () => root.render(createElement(McpSettings, { cwd: "/old" })))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/new" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  expect(section.textContent).toContain("new-location")
  await act(async () => finishOld([{ name: "old-location", status: { status: "connected" } }]))
  expect(section.textContent).not.toContain("old-location")
})

function serverButton(section: HTMLElement, label: string) {
  return [...section.querySelectorAll("button")].find((button) => button.textContent?.trim() === label)!
}

it("connects, disconnects and refreshes server MCPs according to status", async () => {
  serverMcpList
    .mockResolvedValueOnce([{ name: "docs", scope: "global", status: { status: "disabled" } }])
    .mockResolvedValueOnce([{ name: "docs", scope: "global", status: { status: "connected" } }])
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  expect(serverButton(section, "disconnect")).toBeUndefined()
  await act(async () => serverButton(section, "connect").click())
  expect(serverMcpAct).toHaveBeenCalledWith("/repo", "docs", "connect")
  expect(section.textContent).toContain("Connected")
  expect(serverButton(section, "connect")).toBeUndefined()
  await act(async () => serverButton(section, "disconnect").click())
  expect(serverMcpAct).toHaveBeenLastCalledWith("/repo", "docs", "disconnect")
})

it("confirms removal, warns about global scope and keeps the row when declined", async () => {
  serverMcpList.mockResolvedValue([{ name: "shared", scope: "global", status: { status: "connected" } }])
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  ask.mockResolvedValueOnce(false)
  await act(async () => serverButton(section, "remove").click())
  expect(ask).toHaveBeenCalledWith(expect.stringContaining("shared across locations"), expect.anything())
  expect(serverMcpAct).not.toHaveBeenCalled()
  await act(async () => serverButton(section, "remove").click())
  expect(serverMcpAct).toHaveBeenCalledWith("/repo", "shared", "remove")
})

it("reports a rejected or stale action with a fixed message and reloads the list", async () => {
  serverMcpList
    .mockResolvedValueOnce([{ name: "gone", status: { status: "failed", error: "SECRET" } }])
    .mockResolvedValueOnce([])
  serverMcpAct.mockRejectedValueOnce(new Error("SECRET body"))
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  await act(async () => serverButton(section, "connect").click())
  expect(section.textContent).toContain("Could not update gone")
  expect(section.textContent).not.toContain("SECRET")
  expect(section.textContent).toContain("No Supercode MCP servers configured")
})

it("adds a server through the runtime API and rejects invalid configuration locally", async () => {
  serverMcpList.mockResolvedValue([])
  await act(async () => root.render(createElement(McpSettings, { cwd: "/repo" })))
  const section = container.querySelector<HTMLElement>('[aria-label="Supercode MCP servers"]')!
  const name = section.querySelector<HTMLInputElement>("input")!
  const text = section.querySelector<HTMLTextAreaElement>("textarea")!
  const setValue = (el: HTMLInputElement | HTMLTextAreaElement, val: string) => {
    const proto = el instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, val)
    el.dispatchEvent(new Event("input", { bubbles: true }))
  }
  await act(async () => {
    setValue(name, "docs")
    setValue(text, "{not json")
  })
  await act(async () => serverButton(section, "Add to Supercode server").click())
  expect(section.textContent).toContain("not valid JSON")
  expect(serverMcpAdd).not.toHaveBeenCalled()
  await act(async () => setValue(text, '{"type":"remote","url":"https://example.com/mcp"}'))
  await act(async () => serverButton(section, "Add to Supercode server").click())
  expect(serverMcpAdd).toHaveBeenCalledWith("/repo", "docs", '{"type":"remote","url":"https://example.com/mcp"}')
})
