import { createServer } from "node:http"
import { expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

it("reads the location-scoped MCP list through the typed client without a mutation", async () => {
  const requests: { method: string; url: string }[] = []
  const server = createServer((request, response) => {
    requests.push({ method: request.method ?? "", url: request.url ?? "" })
    response.setHeader("content-type", "application/json")
    response.end(
      JSON.stringify({
        location: { directory: "/fixture" },
        data: [
          { name: "global-docs", scope: "global", status: { status: "connected" } },
          { name: "project-issues", scope: "project", status: { status: "needs_auth", error: "do-not-render" } },
        ],
      }),
    )
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    const servers = await transport.mcp("/fixture")
    expect(servers).toEqual([
      { name: "global-docs", scope: "global", status: { status: "connected" } },
      {
        name: "project-issues",
        scope: "project",
        status: { status: "needs_auth", error: "See the server CLI for details" },
      },
    ])
    expect(JSON.stringify(servers)).not.toContain("do-not-render")
    expect(requests).toHaveLength(1)
    expect(requests[0].method).toBe("GET")
    expect(decodeURIComponent(requests[0].url)).toContain("location[directory]=/fixture")
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})

it("sends location-scoped add, connect, disconnect and remove requests and rejects unknown servers", async () => {
  const requests: { method: string; url: string; body: string }[] = []
  const server = createServer((request, response) => {
    const chunks: Buffer[] = []
    request.on("data", (chunk: Buffer) => chunks.push(chunk))
    request.on("end", () => {
      const url = decodeURIComponent(request.url ?? "")
      requests.push({ method: request.method ?? "", url, body: Buffer.concat(chunks).toString() })
      response.setHeader("content-type", "application/json")
      if (url.includes("/missing/")) {
        response.statusCode = 404
        response.end(JSON.stringify({ _tag: "McpServerNotFoundError", name: "missing" }))
        return
      }
      response.statusCode = 204
      response.end()
    })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    await transport.mcpAdd("/fixture", "docs", { type: "remote", url: "https://example.com/mcp" })
    await transport.mcpAct("/fixture", "docs", "connect")
    await transport.mcpAct("/fixture", "docs", "disconnect")
    await transport.mcpAct("/fixture", "docs", "remove")
    await expect(transport.mcpAct("/fixture", "missing", "connect")).rejects.toBeDefined()
    expect(requests.map((req) => `${req.method} ${req.url.split("?")[0]}`)).toEqual([
      "PUT /api/experimental/mcp/docs",
      "POST /api/experimental/mcp/docs/connect",
      "POST /api/experimental/mcp/docs/disconnect",
      "DELETE /api/experimental/mcp/docs",
      "POST /api/experimental/mcp/missing/connect",
    ])
    for (const req of requests) expect(req.url).toContain("location[directory]=/fixture")
    expect(JSON.parse(requests[0].body)).toEqual({ config: { type: "remote", url: "https://example.com/mcp" } })
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})
