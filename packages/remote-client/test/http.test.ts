import { Http } from "@supercode/remote-client/http"
import { RemoteAccount } from "@supercode/schema/remote-account"
import { describe, expect, test } from "bun:test"

interface Recorded {
  readonly url: string
  readonly method: string
  readonly headers: Headers
  readonly body: string | undefined
}

const decode = (body: unknown): string | undefined => {
  if (typeof body === "string") return body
  if (body instanceof Uint8Array) return new TextDecoder().decode(body)
  return undefined
}

/** A fetch that records what was sent and answers with whatever the test says. */
function recorder(reply: (request: Recorded) => unknown, init: ResponseInit = {}) {
  const requests: Recorded[] = []
  const fetch = async (input: Parameters<typeof globalThis.fetch>[0], options?: RequestInit) => {
    const request: Recorded = {
      url: String(input),
      method: options?.method ?? "GET",
      headers: new Headers(options?.headers),
      body: decode(options?.body),
    }
    requests.push(request)
    return Response.json(reply(request), init)
  }
  return { fetch: Object.assign(fetch, { preconnect: () => undefined }), requests }
}

const machine = { id: "mch_1", name: "workstation", generation: 0, status: "offline", metadata_only: false, created: 0 }
const account = { id: "acct_1", email: "a@b.co", created: 0 }
const tokens = { access: "tok", access_expires_at: 0, refresh: "ref", refresh_expires_at: 0 }

describe("the control-plane client", () => {
  test("reads a machine list through the shared contract", async () => {
    const { fetch, requests } = recorder(() => ({ data: [machine] }))
    const client = Http.make({ baseUrl: "https://remote.test", fetch })

    const result = await client.machines.list({})

    expect(requests[0].url).toBe("https://remote.test/api/remote/machine")
    expect(requests[0].method).toBe("GET")
    expect(result.data).toHaveLength(1)
    expect(String(result.data[0].id)).toBe("mch_1")
    expect(result.data[0].status).toBe("offline")
  })

  test("posts a login and attaches the bearer token once there is one", async () => {
    const { fetch, requests } = recorder((request) =>
      request.url.endsWith("/account/login") ? { account, tokens } : { data: [] },
    )
    let token: string | undefined
    const client = Http.make({ baseUrl: "https://remote.test/", fetch, token: () => token })

    await client.account.login({ payload: { email: RemoteAccount.Email.make("a@b.co"), password: "correct horse" } })
    expect(requests[0].url).toBe("https://remote.test/api/remote/account/login")
    expect(requests[0].method).toBe("POST")
    expect(JSON.parse(requests[0].body ?? "")).toEqual({ email: "a@b.co", password: "correct horse" })
    expect(requests[0].headers.get("authorization")).toBeNull()

    token = "tok"
    await client.machines.list({})
    expect(requests[1].headers.get("authorization")).toBe("Bearer tok")
  })

  test("applies the credentials mode the web build needs", async () => {
    const modes: Array<string | undefined> = []
    const fetch = Object.assign(
      async (_input: Parameters<typeof globalThis.fetch>[0], options?: RequestInit) => {
        modes.push(options?.credentials)
        return Response.json({ status: "ok", version: "1", started: 0 })
      },
      { preconnect: () => undefined },
    )
    const client = Http.make({ baseUrl: "https://remote.test", fetch, credentials: "include" })

    await client.health.live({})
    expect(modes).toEqual(["include"])
  })

  test("rejects with the tagged error the contract declares", async () => {
    const { fetch } = recorder(() => ({ _tag: "UnauthorizedError", message: "Invalid or expired access token" }), {
      status: 401,
    })
    const client = Http.make({ baseUrl: "https://remote.test", fetch })

    const error: unknown = await client.account.me({}).catch((failure: unknown) => failure)
    const tag = typeof error === "object" && error !== null && "_tag" in error ? error._tag : undefined
    expect(tag).toBe("UnauthorizedError")
    expect(error instanceof Error ? error.message : undefined).toBe("Invalid or expired access token")
  })
})
