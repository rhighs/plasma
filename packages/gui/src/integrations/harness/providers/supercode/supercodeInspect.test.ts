import { createServer } from "node:http"
import { expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

const breakdown = {
  model: { id: "m", providerID: "p" },
  limit: { context: 200000 },
  total: 1200,
  estimated: true,
  categories: [{ category: "mcp", tokens: 1200 }],
  items: [{ category: "mcp", label: "docs_search", source: "docs", tokens: 1200 }],
  omitted: [{ server: "broken", status: "failed", error: "do-not-render secret-token" }],
}

it("reads skill roots and the context breakdown through the typed client and drops raw MCP errors", async () => {
  const requests: { method: string; url: string }[] = []
  const server = createServer((request, response) => {
    requests.push({ method: request.method ?? "", url: request.url ?? "" })
    response.setHeader("content-type", "application/json")
    if (request.url?.startsWith("/api/skill/root"))
      return void response.end(
        JSON.stringify({
          location: { directory: "/fixture" },
          data: [
            { source: "/home/u/.codex/skills", type: "directory", status: "loaded", skills: 2 },
            { source: "/home/u/gone", type: "directory", status: "missing", skills: 0 },
          ],
        }),
      )
    if (request.url?.includes("/context/breakdown")) return void response.end(JSON.stringify({ data: breakdown }))
    response.statusCode = 404
    response.end("{}")
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })

    expect(await transport.skillRoots("/fixture")).toEqual([
      { source: "/home/u/.codex/skills", type: "directory", status: "loaded", skills: 2 },
      { source: "/home/u/gone", type: "directory", status: "missing", skills: 0 },
    ])
    const inspection = await transport.contextBreakdown("ses_1")
    expect(inspection.items).toEqual(breakdown.items)
    expect(inspection.omitted).toEqual([{ server: "broken", status: "failed" }])
    expect(JSON.stringify(inspection)).not.toContain("do-not-render")
    expect(requests.map((req) => req.method)).toEqual(["GET", "GET"])
    expect(decodeURIComponent(requests[0].url)).toContain("location[directory]=/fixture")
    expect(requests[1].url).toBe("/api/session/ses_1/context/breakdown")
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})

it("rejects the context breakdown when the server cannot size it", async () => {
  const server = createServer((_request, response) => {
    response.statusCode = 503
    response.setHeader("content-type", "application/json")
    response.end(JSON.stringify({ _tag: "ServiceUnavailableError", service: "context breakdown", message: "no model" }))
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    await expect(transport.contextBreakdown("ses_1")).rejects.toBeDefined()
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})
