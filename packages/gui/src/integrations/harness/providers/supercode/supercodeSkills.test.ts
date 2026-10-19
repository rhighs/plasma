import { createServer } from "node:http"
import { afterEach, describe, expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

describe("Supercode skill HTTP contract", () => {
  const requests: Array<{ url: string; body: string }> = []
  const server = createServer((request, response) => {
    const chunks: Uint8Array[] = []
    request.on("data", (chunk: Uint8Array) => chunks.push(chunk))
    request.on("end", () => {
      requests.push({ url: request.url ?? "", body: Buffer.concat(chunks).toString("utf8") })
      response.setHeader("content-type", "application/json")
      response.end(
        request.url?.startsWith("/api/skill")
          ? JSON.stringify({
              location: { directory: "/remote" },
              data: [
                {
                  id: "project-review",
                  name: "review",
                  description: "Review",
                  path: "/remote/.agents/review/SKILL.md",
                  content: "PRIVATE_SKILL_BODY",
                  usage: { loads: 0 },
                },
              ],
            })
          : JSON.stringify({ id: "message-1" }),
      )
    })
  })

  afterEach(() => {
    requests.length = 0
  })

  it("requests skills for the execution location and posts ID attachments without skill content", async () => {
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
    try {
      const address = server.address()
      if (!address || typeof address === "string") throw new Error("No HTTP port")
      const transport = createSupercodeTransport({
        resolveEndpoint: async () => ({ url: `http://127.0.0.1:${address.port}`, password: "fixture" }),
      })
      expect(await transport.skills("/remote")).toEqual([
        {
          id: "project-review",
          name: "review",
          description: "Review",
          path: "/remote/.agents/review/SKILL.md",
        },
      ])
      await transport.prompt({ sessionID: "sc_fixture", text: "/review inspect", skills: ["project-review"] })
      expect(decodeURIComponent(requests[0]?.url ?? "")).toContain("location[directory]=/remote")
      expect(requests[1]?.url).toContain("/api/session/sc_fixture/prompt")
      expect(JSON.parse(requests[1]?.body ?? "null")).toMatchObject({
        text: "/review inspect",
        skills: [{ id: "project-review" }],
      })
      expect(requests[1]?.body).not.toContain("PRIVATE_SKILL_BODY")
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()))
    }
  })
})
