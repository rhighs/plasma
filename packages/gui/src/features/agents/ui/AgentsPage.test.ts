// @vitest-environment happy-dom
import type { AgentInfo } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { agentErrorMessage, saveAgentFromSession, type AgentsTransport } from "../model/supercodeAgents"
import { AgentsPage } from "./AgentsPage"
import { SaveAgentDialog } from "./SaveAgentDialog"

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
  document.body.innerHTML = ""
  vi.unstubAllGlobals()
})

const tick = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))))

const agent = (id: string, extra: Partial<AgentInfo> = {}): AgentInfo => ({
  id,
  name: id,
  request: { settings: {}, headers: {}, body: {} },
  mode: "primary",
  hidden: false,
  permissions: [],
  ...extra,
})

const saved = (id: string, sessionID = "ses_a", extra: Partial<AgentInfo> = {}) =>
  agent(id, {
    description: "Reviews diffs",
    model: { id: "gpt-test", providerID: "openai", variant: "high" },
    steps: 7,
    provenance: { sessionID, title: "Good work", date: "2026-10-19T10:00:00.000Z", agent: "build" },
    ...extra,
  })

function fake(initial: AgentInfo[], opts: { connected?: boolean } = {}) {
  const rows = [...initial]
  const calls = { save: [] as unknown[], update: [] as unknown[] }
  const transport: AgentsTransport = {
    connect: async () => (opts.connected === false ? "unavailable" : "connected"),
    agents: async () => rows.map((row) => ({ ...row })),
    saveAgent: async (input) => {
      calls.save.push(input)
      if (rows.some((row) => row.id === input.id)) {
        throw Object.assign(new Error("Agent already exists"), { name: "ConflictError" })
      }
      const row = saved(input.id, input.sessionID, { description: input.description })
      rows.push(row)
      return row
    },
    updateAgent: async (input) => {
      calls.update.push(input)
      const row = rows.find((item) => item.id === input.id)
      if (!row) throw Object.assign(new Error("Agent not found"), { name: "AgentNotFoundError" })
      row.description = input.description
      return { ...row }
    },
  }
  return { rows, calls, transport }
}

const type = (el: HTMLInputElement, val: string) => {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!
  act(() => {
    set.call(el, val)
    el.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

const click = (el: Element | null) => act(() => void (el as HTMLElement).click())

describe("saved agents page", () => {
  it("lists only saved agents with provenance and never renders request credentials", async () => {
    const server = fake([
      agent("build"),
      saved("reviewer", "ses_a", {
        request: { settings: {}, headers: { authorization: "Bearer SECRET-TOKEN" }, body: { api_key: "SECRET-KEY" } },
      }),
    ])
    act(() => root.render(createElement(AgentsPage, { cwd: "/repo", transport: server.transport })))
    await tick()
    expect(host.textContent).toContain("reviewer")
    expect(host.textContent).toContain("openai/gpt-test#high")
    expect(host.textContent).toContain("from Good work")
    expect(host.textContent).not.toContain("build")
    expect(host.innerHTML).not.toContain("SECRET")
  })

  it("edits the description through the server and reloads the row", async () => {
    const server = fake([saved("reviewer")])
    act(() => root.render(createElement(AgentsPage, { cwd: "/repo", transport: server.transport })))
    await tick()
    click(host.querySelector('[aria-label="Edit description of reviewer"]'))
    type(host.querySelector<HTMLInputElement>('[aria-label="Description for reviewer"]')!, "Strict reviewer")
    click(host.querySelector('button[type="submit"]'))
    await tick()
    expect(server.calls.update).toEqual([{ directory: "/repo", id: "reviewer", description: "Strict reviewer" }])
    expect(host.textContent).toContain("Strict reviewer")
  })

  it("reports a stale agent that vanished on the server and refreshes the list", async () => {
    const server = fake([saved("reviewer")])
    act(() => root.render(createElement(AgentsPage, { cwd: "/repo", transport: server.transport })))
    await tick()
    click(host.querySelector('[aria-label="Edit description of reviewer"]'))
    server.rows.length = 0
    click(host.querySelector('button[type="submit"]'))
    await tick()
    expect(host.textContent).toContain("no longer exists")
    expect(host.textContent).toContain("No saved agents yet")
  })

  it("shows an unavailable state without a server", async () => {
    const server = fake([], { connected: false })
    act(() => root.render(createElement(AgentsPage, { cwd: "/repo", transport: server.transport })))
    await tick()
    expect(host.textContent).toContain("server is unavailable")
  })
})

describe("save as agent", () => {
  const mount = (server: ReturnType<typeof fake>, onSaved = vi.fn(), sessionID = "ses_a") => {
    act(() =>
      root.render(
        createElement(SaveAgentDialog, {
          directory: "/repo",
          sessionID,
          sessionTitle: "Good work",
          transport: server.transport,
          onSaved,
          onClose: vi.fn(),
        }),
      ),
    )
    return onSaved
  }
  const form = () => document.body.querySelector("form")!
  const submit = () => act(() => void form().dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })))

  it("saves the session at the chosen scope and reports the saved agent", async () => {
    const server = fake([])
    const onSaved = mount(server)
    type(document.body.querySelector<HTMLInputElement>('[aria-label="Agent name"]')!, "reviewer")
    type(document.body.querySelector<HTMLInputElement>('[aria-label="Agent description"]')!, "Reviews diffs")
    const scope = document.body.querySelector<HTMLSelectElement>('[aria-label="Agent scope"]')!
    act(() => {
      scope.value = "global"
      scope.dispatchEvent(new Event("change", { bubbles: true }))
    })
    submit()
    await tick()
    expect(server.calls.save).toEqual([
      { directory: "/repo", sessionID: "ses_a", id: "reviewer", scope: "global", description: "Reviews diffs" },
    ])
    expect(onSaved).toHaveBeenCalledWith(expect.objectContaining({ id: "reviewer" }))
  })

  it("blocks an invalid name before any request and surfaces a name conflict from the server", async () => {
    const server = fake([saved("taken")])
    const onSaved = mount(server)
    const name = document.body.querySelector<HTMLInputElement>('[aria-label="Agent name"]')!
    type(name, "../escape")
    submit()
    await tick()
    expect(server.calls.save).toEqual([])
    expect(document.body.textContent).toContain("Use letters, digits")
    type(name, "taken")
    submit()
    await tick()
    expect(document.body.textContent).toContain("already exists")
    expect(onSaved).not.toHaveBeenCalled()
  })

  it("rejects a response that does not record the saved session as its origin", async () => {
    const server = fake([])
    server.transport.saveAgent = async () => saved("reviewer", "ses_other")
    await expect(
      saveAgentFromSession(server.transport, {
        directory: "/repo",
        sessionID: "ses_a",
        id: "reviewer",
        scope: "project",
      }),
    ).rejects.toThrow("origin")
    server.transport.saveAgent = async () => agent("reviewer")
    await expect(
      saveAgentFromSession(server.transport, {
        directory: "/repo",
        sessionID: "ses_a",
        id: "reviewer",
        scope: "project",
      }),
    ).rejects.toThrow("origin")
  })

  it("maps unknown-session and unavailable failures to messages", () => {
    expect(agentErrorMessage(Object.assign(new Error("x"), { name: "SessionNotFoundError" }))).toContain(
      "no longer exists",
    )
    expect(agentErrorMessage(Object.assign(new Error("x"), { name: "ServiceUnavailableError" }))).toContain(
      "unavailable",
    )
  })
})
