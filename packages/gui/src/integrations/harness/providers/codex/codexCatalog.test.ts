import { afterEach, beforeEach, describe, expect, it } from "vitest"
import { acquireHarnessBridge, configureChildBackend } from "../../core/child"
import { discoverCodexModels } from "./codexCatalog"

const handlers = new Map<string, (event: { payload: unknown }) => void>()
let requests: { method: string; params?: Record<string, unknown> }[]
let killed: string[]
let release: () => void
let fail: boolean

beforeEach(async () => {
  requests = []
  killed = []
  fail = false
  configureChildBackend({
    async listen<T>(event: string, handler: (event: { payload: T }) => void) {
      handlers.set(event, handler as (event: { payload: unknown }) => void)
      return () => {
        handlers.delete(event)
      }
    },
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      if (command === "harness_resolve_codex") return { path: "codex" } as T
      if (command === "harness_spawn") return 123 as T
      if (command === "harness_kill") killed.push(String(args?.sessionId))
      if (command === "harness_write") {
        const request = JSON.parse(String(args?.line)) as {
          id?: number
          method: string
          params?: Record<string, unknown>
        }
        requests.push(request)
        if (request.id === undefined) return undefined as T
        const result =
          request.method === "account/read"
            ? { account: { type: "chatgpt" } }
            : request.method === "model/list"
              ? request.params?.cursor
                ? {
                    data: [
                      { model: "hidden-codex", hidden: true },
                      { model: "current-codex", isDefault: true },
                    ],
                    nextCursor: null,
                  }
                : { data: [{ model: "older-codex" }], nextCursor: "page-2" }
              : {}
        const response =
          fail && request.method === "model/list"
            ? { id: request.id, error: { code: -1, message: "Catalog unavailable" } }
            : { id: request.id, result }
        handlers.get("harness-stdout")?.({ payload: { sessionId: args?.sessionId, line: JSON.stringify(response) } })
      }
      return undefined as T
    },
  })
  release = await acquireHarnessBridge()
})

afterEach(async () => {
  release()
  await new Promise((resolve) => setTimeout(resolve, 0))
})

describe("Codex catalog discovery", () => {
  it("requests hidden models on every page, keeps the native IDs, and shuts down the probe", async () => {
    const models = await discoverCodexModels("/workspace")
    expect(requests.filter((request) => request.method === "model/list").map((request) => request.params)).toEqual([
      { includeHidden: true },
      { includeHidden: true, cursor: "page-2" },
    ])
    expect(models.map((model) => model.nativeId)).toEqual(["current-codex", "older-codex", "hidden-codex"])
    expect(killed).toHaveLength(1)
  })

  it("reports discovery failure and still shuts down the probe", async () => {
    fail = true
    await expect(discoverCodexModels("/workspace")).rejects.toThrow("Catalog unavailable")
    expect(killed).toHaveLength(1)
  })
})
