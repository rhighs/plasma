import { expect, test } from "bun:test"
import { nativeControlPlaneFetch, nativeControlPlaneOrigin } from "../src/client/origin.js"

test("native control-plane origin accepts only a canonical phone-reachable HTTPS origin", () => {
  expect(nativeControlPlaneOrigin("https://REMOTE.example.test:443/")).toBe("https://remote.example.test")

  for (const value of [
    "",
    "http://remote.example.test",
    "https://user:password@remote.example.test",
    "https://remote.example.test/remote.html",
    "https://remote.example.test/?next=/remote.html",
    "https://remote.example.test/#run=run_123",
    "https://localhost.",
    "https://127.0.0.1",
    "https://[::1]",
    "https://[::ffff:127.0.0.1]",
    "https://[::ffff:7f00:1]",
  ])
    expect(() => nativeControlPlaneOrigin(value)).toThrow()
})

test("native bearer fetch cannot cross the configured origin or follow redirects", async () => {
  const calls: Array<{ readonly request: string; readonly init: RequestInit | undefined }> = []
  const platformFetch: typeof fetch = Object.assign(
    async (request: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]) => {
      calls.push({ request: String(request), init })
      return new Response()
    },
    { preconnect: fetch.preconnect },
  )
  const secureFetch = nativeControlPlaneFetch("https://remote.example.test/", platformFetch)

  await secureFetch("https://remote.example.test/api/remote/account/me")

  expect(calls).toEqual([
    {
      request: "https://remote.example.test/api/remote/account/me",
      init: { credentials: "omit", redirect: "error" },
    },
  ])
  expect(() => secureFetch("https://other.example.test/api/remote/account/me")).toThrow("crossed the configured origin")
})
