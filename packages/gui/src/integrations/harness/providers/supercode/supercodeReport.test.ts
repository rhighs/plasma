import { createServer } from "node:http"
import { expect, it } from "vitest"
import { createSupercodeTransport } from "./supercodeTransport"

const req = {
  confirm: true as const,
  server: "endurance",
  board: "supercode",
  key: "draft-0001",
  title: "Broken",
  expected: "",
  actual: "",
  steps: "",
  evidence: "{}",
}

async function withServer(
  status: number,
  body: unknown,
  run: (url: string, seen: { method: string; url: string; body: string }[]) => Promise<void>,
) {
  const seen: { method: string; url: string; body: string }[] = []
  const server = createServer((request, response) => {
    const chunks: Buffer[] = []
    request.on("data", (chunk: Buffer) => chunks.push(chunk))
    request.on("end", () => {
      seen.push({
        method: request.method ?? "",
        url: decodeURIComponent(request.url ?? ""),
        body: Buffer.concat(chunks).toString(),
      })
      response.statusCode = status
      response.setHeader("content-type", "application/json")
      response.end(JSON.stringify(body))
    })
  })
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve))
  try {
    const address = server.address()
    if (!address || typeof address === "string") throw new Error("No HTTP port")
    await run(`http://127.0.0.1:${address.port}`, seen)
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()))
  }
}

it("posts the confirmed report to the server route and returns the verified issue", async () => {
  await withServer(
    200,
    { location: { directory: "/fixture" }, data: { ref: "END-5", title: "Broken" } },
    async (url, seen) => {
      const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
      expect(await transport.reportEndurance("/fixture", req)).toEqual({ ref: "END-5", title: "Broken" })
      expect(seen).toHaveLength(1)
      expect(seen[0]!.method).toBe("POST")
      expect(seen[0]!.url).toContain("/api/report/endurance")
      expect(seen[0]!.url).toContain("location[directory]=/fixture")
      expect(JSON.parse(seen[0]!.body)).toMatchObject({ confirm: true, key: "draft-0001", server: "endurance" })
    },
  )
})

it("rejects instead of claiming submission when the service is unavailable or the server is unknown", async () => {
  await withServer(503, { _tag: "ServiceUnavailableError", message: "Endurance is unavailable" }, async (url) => {
    const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
    await expect(transport.reportEndurance("/fixture", req)).rejects.toThrow("Endurance is unavailable")
  })
  await withServer(400, { _tag: "InvalidRequestError", message: "Endurance server not found: nope" }, async (url) => {
    const transport = createSupercodeTransport({ resolveEndpoint: async () => ({ url, password: "fixture" }) })
    await expect(transport.reportEndurance("/fixture", { ...req, server: "nope" })).rejects.toThrow("not found")
  })
})

it("fails with no server connected", async () => {
  const transport = createSupercodeTransport({ resolveEndpoint: async () => null })
  await expect(transport.reportEndurance("/fixture", req)).rejects.toThrow("No Supercode server is connected")
})
