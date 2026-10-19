import { expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createData } from "../src/solid"
import { Supercode } from "../src/promise"

test("saving and updating an agent identity posts to the server and refreshes the agent list", async () => {
  const location = { directory: "/project" }
  const agents: { id: string; description?: string }[] = [{ id: "build" }]
  const calls: { method: string; path: string; body?: unknown }[] = []
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async (input, init) => {
      const request = input instanceof Request ? input : new Request(input, init)
      const url = new URL(request.url)
      if (url.pathname === "/api/location") return Response.json(location)
      const body = request.method === "GET" ? undefined : await request.json()
      calls.push({ method: request.method, path: url.pathname, body })
      if (request.method === "POST" && url.pathname === "/api/agent") {
        const saved = { id: body.id, description: body.description }
        agents.push(saved)
        return Response.json({ location, data: saved })
      }
      if (request.method === "PATCH" && url.pathname === "/api/agent/mine") {
        agents[1].description = body.description
        return Response.json({ location, data: agents[1] })
      }
      return Response.json({ location, data: agents })
    },
  })
  const setup = createRoot((dispose) => ({
    data: createData({
      api: () => api,
      directory: location.directory,
      event: { on: () => () => {}, listen: () => () => {} },
    }),
    dispose,
  }))
  try {
    await setup.data.location.agent.sync()
    expect(setup.data.location.agent.list()?.map((agent) => agent.id)).toEqual(["build"])

    const saved = await setup.data.location.agent.save({
      sessionID: "ses_one",
      id: "mine",
      scope: "project",
      description: "First",
    })
    expect(saved).toMatchObject({ id: "mine" })
    expect(calls.find((call) => call.method === "POST")?.body).toEqual({
      sessionID: "ses_one",
      id: "mine",
      scope: "project",
      description: "First",
    })
    expect(setup.data.location.agent.list()?.map((agent) => agent.id)).toEqual(["build", "mine"])

    await setup.data.location.agent.update({ agentID: "mine", description: "Second" })
    expect(setup.data.location.agent.list()?.[1]).toMatchObject({ id: "mine", description: "Second" })
  } finally {
    setup.dispose()
  }
})

test("a rejected save leaves the cached agent list untouched", async () => {
  const location = { directory: "/project" }
  const api = Supercode.make({
    baseUrl: "http://supercode.local",
    fetch: async (input, init) => {
      const request = input instanceof Request ? input : new Request(input, init)
      const url = new URL(request.url)
      if (url.pathname === "/api/location") return Response.json(location)
      if (request.method === "POST")
        return Response.json({ _tag: "ConflictError", message: "Agent already exists: build" }, { status: 409 })
      return Response.json({ location, data: [{ id: "build" }] })
    },
  })
  const setup = createRoot((dispose) => ({
    data: createData({
      api: () => api,
      directory: location.directory,
      event: { on: () => () => {}, listen: () => () => {} },
    }),
    dispose,
  }))
  try {
    await setup.data.location.agent.sync()
    await expect(
      setup.data.location.agent.save({ sessionID: "ses_one", id: "build", scope: "global" }),
    ).rejects.toThrow()
    expect(setup.data.location.agent.list()?.map((agent) => agent.id)).toEqual(["build"])
  } finally {
    setup.dispose()
  }
})
