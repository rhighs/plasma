import { expect, test } from "bun:test"
import { Connection } from "@supercode/remote-client"
import { nativeControlPlaneFetch, nativeControlPlaneOrigin, nativeControlPlaneSocket } from "../src/client/origin.js"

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

test("native socket opener refuses off-origin and cleartext URLs before the platform sees the ticket", () => {
  const opened: string[] = []
  const open = nativeControlPlaneSocket("https://remote.example.test/", (url) => {
    opened.push(url)
    return { send: () => undefined, close: () => undefined, addEventListener: () => undefined }
  })

  open("wss://remote.example.test/api/remote/client?ticket=t1")
  expect(opened).toEqual(["wss://remote.example.test/api/remote/client?ticket=t1"])

  for (const url of [
    "wss://other.example.test/api/remote/client?ticket=t2",
    "ws://remote.example.test/api/remote/client?ticket=t3",
    "wss://remote.example.test:8443/api/remote/client?ticket=t4",
    "wss://user:pw@remote.example.test/api/remote/client?ticket=t5",
    "wss://remote.example.test/api/remote/client?ticket=t6#frag",
  ])
    expect(() => open(url)).toThrow("crossed the configured origin")
  expect(opened).toHaveLength(1)
})

test("a refused native socket reaches the connection as a reconnecting error without opening", async () => {
  const opened: string[] = []
  const statuses: string[] = []
  const connection = Connection.open({
    url: "https://other.example.test",
    ticket: async () => "t",
    onFrame: () => undefined,
    onStatus: (status, _attempt, err) => statuses.push(`${status}:${err ?? ""}`),
    reconnectDelay: 5,
    open: nativeControlPlaneSocket("https://remote.example.test", (url) => {
      opened.push(url)
      throw new Error("must not open")
    }),
  })
  await new Promise((resolve) => setTimeout(resolve, 30))
  connection.dispose()

  expect(opened).toEqual([])
  expect(statuses).toContain("reconnecting:Control-plane socket crossed the configured origin")
})
