import { createServer } from "node:http"
import { expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

const info = {
  id: "reviewer",
  name: "reviewer",
  request: { settings: {}, headers: {}, body: {} },
  mode: "primary",
  hidden: false,
  permissions: [],
  provenance: { sessionID: "ses_one", date: "2026-10-19T10:00:00.000Z", agent: "build" },
}

it("lists, saves and edits agents with location-scoped typed requests and surfaces server rejections", async () => {
  const requests: { method: string; url: string; body: string }[] = []
  const server = createServer((request, response) => {
    const chunks: Buffer[] = []
    request.on("data", (chunk: Buffer) => chunks.push(chunk))
    request.on("end", () => {
      const url = decodeURIComponent(request.url ?? "")
      const body = Buffer.concat(chunks).toString()
      requests.push({ method: request.method ?? "", url, body })
      response.setHeader("content-type", "application/json")
      if (request.method === "POST" && body.includes("taken")) {
        response.statusCode = 409
        response.end(JSON.stringify({ _tag: "ConflictError", message: "Agent already exists: taken" }))
        return
      }
      if (request.method === "PATCH" && url.includes("/missing")) {
        response.statusCode = 404
        response.end(JSON.stringify({ _tag: "AgentNotFoundError", message: "Agent not found" }))
        return
      }
      const data = request.method === "GET" ? [info] : info
      response.end(JSON.stringify({ location: { directory: "/fixture" }, data }))
    })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    expect(await transport.agents("/fixture")).toEqual([info])
    expect(
      await transport.saveAgent({ directory: "/fixture", sessionID: "ses_one", id: "reviewer", scope: "global" }),
    ).toEqual(info)
    await transport.updateAgent({ directory: "/fixture", id: "reviewer", description: "Reviews diffs" })
    await expect(
      transport.saveAgent({ directory: "/fixture", sessionID: "ses_one", id: "taken", scope: "project" }),
    ).rejects.toMatchObject({ name: "ConflictError" })
    await expect(
      transport.updateAgent({ directory: "/fixture", id: "missing", description: "x" }),
    ).rejects.toMatchObject({ name: "AgentNotFoundError" })
    expect(requests.map((req) => `${req.method} ${req.url.split("?")[0]}`)).toEqual([
      "GET /api/agent",
      "POST /api/agent",
      "PATCH /api/agent/reviewer",
      "POST /api/agent",
      "PATCH /api/agent/missing",
    ])
    for (const req of requests) expect(req.url).toContain("location[directory]=/fixture")
    expect(JSON.parse(requests[1].body)).toEqual({ sessionID: "ses_one", id: "reviewer", scope: "global" })
    expect(JSON.parse(requests[2].body)).toEqual({ description: "Reviews diffs" })
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})

it("creates a session with a saved agent only when one is chosen", async () => {
  const bodies: string[] = []
  const server = createServer((request, response) => {
    const chunks: Buffer[] = []
    request.on("data", (chunk: Buffer) => chunks.push(chunk))
    request.on("end", () => {
      bodies.push(Buffer.concat(chunks).toString())
      response.setHeader("content-type", "application/json")
      response.end(JSON.stringify({ location: { directory: "/fixture" }, data: { id: "ses_new" } }))
    })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
    })
    await transport.createSession({ directory: "/fixture", agent: "reviewer" }).catch(() => undefined)
    await transport.createSession({ directory: "/fixture" }).catch(() => undefined)
    expect(JSON.parse(bodies[0]).agent).toBe("reviewer")
    expect("agent" in JSON.parse(bodies[1])).toBe(false)
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
})
