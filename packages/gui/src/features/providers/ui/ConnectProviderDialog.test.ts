// @vitest-environment happy-dom
import { createServer } from "node:http"
import { once } from "node:events"
import { Supercode, type IntegrationInfo } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { ConnectProviderDialog } from "./ConnectProviderDialog"
import { modelsFor, resetHarnessModelOverlays, setHarnessModels } from "../../sessions/model/models"

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: async () => undefined }))

const location = { directory: "/workspace", projectID: "project" }
const time = { created: 1, expires: Date.now() + 60_000 }
let container: HTMLDivElement
let root: Root
let server: ReturnType<typeof createServer>
let client: ReturnType<typeof Supercode.make>
let requests: { method: string; url: URL; body: string }[]
let integrations: IntegrationInfo[]
let handle: (url: URL, method: string, body: string) => { status: number; data?: unknown } | undefined

beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  localStorage.clear()
  requests = []
  integrations = [
    {
      id: "openai",
      name: "OpenAI",
      methods: [
        { type: "key" },
        { type: "oauth", id: "browser", label: "Sign in with ChatGPT" },
        { type: "oauth", id: "code", label: "Use authorization code" },
        { type: "command", id: "command", label: "Use CLI login", command: ["provider", "login"] },
      ],
      connections: [],
    },
    { id: "anthropic", name: "Anthropic", methods: [{ type: "key" }], connections: [] },
  ]
  handle = () => undefined
  server = createServer((request, response) => {
    let body = ""
    request.on("data", (chunk) => {
      body += String(chunk)
    })
    request.on("end", () => {
      response.setHeader("access-control-allow-origin", "*")
      response.setHeader("access-control-allow-methods", "GET, POST, PATCH, DELETE, OPTIONS")
      response.setHeader("access-control-allow-headers", "content-type, authorization")
      if (request.method === "OPTIONS") {
        response.writeHead(204)
        response.end()
        return
      }
      const url = new URL(request.url ?? "/", "http://localhost")
      const method = request.method ?? "GET"
      requests.push({ method, url, body })
      const custom = handle(url, method, body)
      const result =
        custom ??
        (url.pathname === "/api/integration"
          ? { status: 200, data: { location, data: integrations } }
          : url.pathname === "/api/provider"
            ? { status: 200, data: { location, data: [{ id: "openai", name: "OpenAI" }] } }
            : url.pathname === "/api/model/catalog"
              ? {
                  status: 200,
                  data: {
                    location,
                    data: {
                      providers: [{ id: "openai", name: "OpenAI" }],
                      models: [
                        {
                          id: "configured-alias",
                          providerID: "openai",
                          name: "Example model",
                          variants: [],
                          contextWindow: 1000,
                        },
                      ],
                    },
                  },
                }
              : url.pathname === "/api/experimental/config/global"
                ? { status: 200, data: {} }
                : { status: 204 })
      response.writeHead(result.status, { "content-type": "application/json" })
      response.end(result.data === undefined ? undefined : JSON.stringify(result.data))
    })
  })
  server.listen(0, "127.0.0.1")
  await once(server, "listening")
  const address = server.address()
  if (!address || typeof address === "string") throw new Error("Test server did not start")
  client = Supercode.make({ baseUrl: `http://127.0.0.1:${address.port}` })
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  resetHarnessModelOverlays()
  vi.unstubAllGlobals()
  server.closeAllConnections()
  await new Promise<void>((resolve, reject) => server.close((error) => (error ? reject(error) : resolve())))
})

async function render(onConnected = vi.fn()) {
  await act(async () =>
    root.render(
      createElement(ConnectProviderDialog, {
        client,
        directory: "/workspace",
        onClose: () => root.unmount(),
        onConnected,
      }),
    ),
  )
  await vi.waitFor(() => expect(document.querySelector('[aria-label="Search providers"]')).not.toBeNull())
  return onConnected
}

function button(text: string) {
  const result = [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (item) => item.textContent?.trim() === text,
  )
  if (!result) throw new Error(`Missing button: ${text}`)
  return result
}

async function click(text: string) {
  await act(async () => button(text).click())
}

function field(label: string) {
  const result = [...document.querySelectorAll("label")]
    .find((item) => item.firstElementChild?.textContent === label)
    ?.querySelector<HTMLInputElement>("input")
  if (!result) throw new Error(`Missing input: ${label}`)
  return result
}

async function input(element: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(element, value)
    element.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

async function selectOpenAI(method: string) {
  await act(async () =>
    [...document.querySelectorAll<HTMLButtonElement>("button")]
      .find((item) => item.textContent?.startsWith("OpenAI"))!
      .click(),
  )
  await click(method)
}

describe("connect provider", () => {
  it("connects an API key through the server and refreshes the project model catalog", async () => {
    const connected = await render()
    await selectOpenAI("API key")
    await input(field("API key"), "test-secret")
    await input(field("Account label (optional)"), "Work")
    await click("Connect")
    await vi.waitFor(() => expect(connected).toHaveBeenCalledOnce())
    const request = requests.find((item) => item.url.pathname.endsWith("/connect/key"))!
    expect(JSON.parse(request.body)).toEqual({ key: "test-secret", label: "Work", answer: {} })
    expect(request.url.searchParams.get("location[directory]")).toBe("/workspace")
    expect(modelsFor("supercode").map((model) => model.id)).toEqual(["supercode:openai/configured-alias"])
    expect(
      requests.find((item) => item.url.pathname === "/api/model/catalog")?.url.searchParams.get("location[directory]"),
    ).toBe("/workspace")
    expect(localStorage.length).toBe(0)
  })

  it("polls browser authorization and clears a previously populated model catalog when the server returns none", async () => {
    setHarnessModels("supercode", [{ id: "supercode:old/model", name: "Old", harness: "supercode" }])
    handle = (url, method) => {
      if (url.pathname.endsWith("/connect/oauth"))
        return {
          status: 200,
          data: {
            location,
            data: {
              attemptID: "con_1",
              url: "https://example.com/login",
              instructions: "Authorize Supercode",
              mode: "auto",
              time,
            },
          },
        }
      if (url.pathname.endsWith("/oauth/con_1") && method === "GET")
        return { status: 200, data: { location, data: { status: "complete", time } } }
      if (url.pathname === "/api/model/catalog")
        return { status: 200, data: { location, data: { providers: [], models: [] } } }
    }
    const connected = await render()
    await selectOpenAI("Sign in with ChatGPT")
    await click("Connect")
    await vi.waitFor(() => expect(connected).toHaveBeenCalledOnce())
    expect(modelsFor("supercode")).toEqual([])
    expect(requests.some((request) => request.method === "DELETE")).toBe(false)
  })

  it("completes code authorization", async () => {
    handle = (url, method) => {
      if (url.pathname.endsWith("/connect/oauth"))
        return {
          status: 200,
          data: {
            location,
            data: {
              attemptID: "con_code",
              url: "https://example.com/login",
              instructions: "Paste the code",
              mode: "code",
              time,
            },
          },
        }
      if (url.pathname.endsWith("/oauth/con_code") && method === "GET")
        return { status: 200, data: { location, data: { status: "pending", time } } }
    }
    const connected = await render()
    await selectOpenAI("Use authorization code")
    await click("Connect")
    await vi.waitFor(() => expect(document.body.textContent).toContain("Authorization code"))
    await input(field("Authorization code"), "test-code")
    await click("Complete sign-in")
    await vi.waitFor(() => expect(connected).toHaveBeenCalledOnce())
    expect(JSON.parse(requests.find((request) => request.url.pathname.endsWith("/complete"))!.body)).toEqual({
      code: "test-code",
    })
  })

  it.each(["oauth", "command"])("cancels a pending %s attempt when going back", async (type) => {
    handle = (url, method) => {
      if (url.pathname.endsWith(`/connect/${type}`))
        return {
          status: 200,
          data: {
            location,
            data: {
              attemptID: "con_pending",
              url: "https://example.com/login",
              instructions: "Authorize",
              mode: "auto",
              time,
            },
          },
        }
      if (url.pathname.endsWith("/con_pending") && method === "GET")
        return { status: 200, data: { location, data: { status: "pending", message: "Waiting", time } } }
    }
    const connected = await render()
    await selectOpenAI(type === "oauth" ? "Sign in with ChatGPT" : "Use CLI login")
    await click("Connect")
    await vi.waitFor(() => expect(document.body.textContent).toContain("Waiting for authorization"))
    await click("Back")
    await vi.waitFor(() =>
      expect(
        requests.some((request) => request.method === "DELETE" && request.url.pathname.endsWith("/con_pending")),
      ).toBe(true),
    )
    expect(connected).not.toHaveBeenCalled()
  })

  it("keeps failed authentication visible without reporting success", async () => {
    handle = (url) =>
      url.pathname.endsWith("/connect/key")
        ? { status: 400, data: { _tag: "InvalidRequestError", message: "Key rejected" } }
        : undefined
    const connected = await render()
    await selectOpenAI("API key")
    await input(field("API key"), "bad-key")
    await click("Connect")
    await vi.waitFor(() => expect(document.querySelector('[role="alert"]')?.textContent).toContain("Key rejected"))
    expect(connected).not.toHaveBeenCalled()
  })

  it("discovers and saves a custom provider without placing the API key in configuration", async () => {
    handle = (url) => {
      if (url.pathname === "/api/experimental/provider/probe")
        return { status: 200, data: { ok: true, status: 200, ms: 2, models: [{ id: "local-model", context: 32000 }] } }
      if (url.pathname === "/api/experimental/config")
        integrations.push({ id: "local", name: "Local", methods: [{ type: "key" }], connections: [] })
    }
    const connected = await render()
    await click("Add custom provider")
    await input(field("Provider name"), "Local")
    await input(field("Base URL"), "http://localhost:1234/v1")
    await input(field("API key (optional for local providers)"), "local-test-secret")
    await click("Test connection and discover models")
    await vi.waitFor(() => expect(document.querySelector('[aria-label="local-model context limit"]')).not.toBeNull())
    await click("Save provider")
    await vi.waitFor(() => expect(connected).toHaveBeenCalledOnce())
    const config = requests.find((request) => request.url.pathname === "/api/experimental/config")!
    expect(JSON.parse(config.body)).toEqual({
      providers: {
        local: {
          name: "Local",
          package: "@supercode/ai/providers/openai-compatible",
          settings: { baseURL: "http://localhost:1234/v1", discover: false },
          models: { "local-model": { limit: { context: 32000 } } },
        },
      },
    })
    expect(config.body).not.toContain("local-test-secret")
    expect(requests.find((request) => request.url.pathname === "/api/integration/local/connect/key")?.body).toContain(
      "local-test-secret",
    )
    expect(localStorage.length).toBe(0)
  })
})
