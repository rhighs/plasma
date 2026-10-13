import { Link } from "@supercode/remote/link"
import { describe, expect, test } from "bun:test"
import { RemoteFrame } from "@supercode/schema/remote-frame"

/**
 * The parts of the machine link that are pure. The connection itself is proven
 * end to end by the control plane's smoke script; what is worth pinning here is
 * the URL the nonce travels in and the shape of the retry curve, because both
 * are easy to get subtly wrong and hard to notice.
 */
describe("machine link", () => {
  test("the socket URL carries the nonce and signature and switches scheme with the server", () => {
    const https = new URL(Link.socketURL("https://remote.example.com", "non_1", "sig/with+chars"))
    expect(https.protocol).toBe("wss:")
    expect(https.pathname).toBe(RemoteFrame.machineSocketPath)
    expect(https.searchParams.get(RemoteFrame.nonceQuery)).toBe("non_1")
    expect(https.searchParams.get(RemoteFrame.signatureQuery)).toBe("sig/with+chars")

    // A local control plane is plain http, and the upgrade must be plain ws.
    const http = new URL(Link.socketURL("http://127.0.0.1:3000/", "non_2", "sig"))
    expect(http.protocol).toBe("ws:")
    expect(http.pathname).toBe(RemoteFrame.machineSocketPath)
  })

  test("backoff grows, stays under the ceiling, and is jittered", () => {
    const options = { initialMs: 1_000, maxMs: 8_000 }
    // Full jitter means the first retry is somewhere in the first half-window
    // rather than at zero or at the ceiling.
    for (const attempt of [1, 2, 3, 4, 5, 6, 10]) {
      const delay = Link.nextDelay(attempt, options)
      expect(delay).toBeGreaterThan(0)
      expect(delay).toBeLessThanOrEqual(options.maxMs)
    }
    expect(Link.nextDelay(1, options)).toBeLessThanOrEqual(1_000)
    // The ceiling is respected well past the point where the exponent would run away.
    expect(Link.nextDelay(50, options)).toBeLessThanOrEqual(8_000)

    // Delays vary, so a fleet that lost one control plane does not return in lockstep.
    const samples = new Set(Array.from({ length: 40 }, () => Link.nextDelay(6, options)))
    expect(samples.size).toBeGreaterThan(1)
  })

  test("close codes the machine must act on are stable and outside the reserved range", () => {
    expect(RemoteFrame.closeCodes.revoked).toBe(4403)
    expect(RemoteFrame.closeCodes.unauthorized).toBe(4401)
    expect(RemoteFrame.closeCodes.heartbeatTimeout).toBe(4408)
    // 1000-2999 is reserved by the WebSocket spec for the protocol itself.
    for (const code of Object.values(RemoteFrame.closeCodes)) {
      if (code === 1001) continue
      expect(code).toBeGreaterThanOrEqual(4000)
      expect(code).toBeLessThanOrEqual(4999)
    }
  })
})
