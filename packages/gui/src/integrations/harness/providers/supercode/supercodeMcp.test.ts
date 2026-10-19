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
