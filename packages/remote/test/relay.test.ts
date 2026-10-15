import { CommandLog } from "@supercode/remote/command-log"
import { RelayExecutor } from "@supercode/remote/relay"
import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

/**
 * The executor's mapping and its dedupe, against a stand-in for the local
 * server.
 *
 * The local server is the boundary to another process, so it is the one thing
 * here that is faked — everything the executor actually decides (which method
 * maps to which call, what a missing parameter answers, whether a retried
 * prompt runs twice) is exercised for real.
 */
function calls(overrides: Partial<Record<string, () => Promise<unknown>>> = {}) {
  const seen: string[] = []
  const client = {
    session: {
      list: (input?: unknown) => {
        seen.push(`list:${JSON.stringify(input ?? null)}`)
        return overrides.list?.() ?? Promise.resolve({ data: [] })
      },
      get: (input: { sessionID: string }) => {
        seen.push(`get:${input.sessionID}`)
        return overrides.get?.() ?? Promise.resolve({ id: input.sessionID })
      },
      active: () => {
        seen.push("active")
        return overrides.active?.() ?? Promise.resolve({})
      },
      interrupt: (input: { sessionID: string }) => {
        seen.push(`interrupt:${input.sessionID}`)
        return overrides.interrupt?.() ?? Promise.resolve({ interrupted: true })
      },
      prompt: (input: unknown) => {
        seen.push(`prompt:${JSON.stringify(input)}`)
        return overrides.prompt?.() ?? Promise.resolve({ inbox: "queued" })
      },
      messages: (input: unknown) => {
        seen.push(`messages:${JSON.stringify(input)}`)
        return overrides.messages?.() ?? Promise.resolve({ data: [], cursor: {} })
      },
    },
    project: {
      list: () => {
        seen.push("projects")
        return overrides.projects?.() ?? Promise.resolve([])
      },
    },
  }
  return { client, seen }
}

const frame = (over: Partial<Record<string, unknown>> = {}) =>
  ({
    t: "req",
    id: "rq_1",
    method: "session.list",
    params: {},
    ...over,
  }) as never

describe("relay executor", () => {
  test("an unimplemented method is refused rather than guessed at", async () => {
    const { client } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(client, frame({ method: "session.diff", params: { machine_id: "mch_1" } })),
    )
    expect(answer).toEqual({
      t: "res",
      id: "rq_1",
      ok: false,
      error: { code: "unsupported", message: "session.diff is not served by this connector yet" },
    })
  })

  test("a method that needs a session id says so instead of calling the server", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(RelayExecutor.execute(client, frame({ method: "session.interrupt" })))
    expect((answer as { error?: { code?: string } }).error?.code).toBe("invalid_request")
    expect(seen).toEqual([])
  })

  test("the read methods map onto their local calls", async () => {
    const { client, seen } = calls()
    await Effect.runPromise(RelayExecutor.execute(client, frame({ method: "session.active" })))
    await Effect.runPromise(RelayExecutor.execute(client, frame({ method: "project.list" })))
    await Effect.runPromise(
      RelayExecutor.execute(client, frame({ method: "session.get", params: { sessionID: "sc_1" } })),
    )
    expect(seen).toEqual(["active", "projects", "get:sc_1"])
  })

  test("a prompt carries its idempotency key through to the local call", async () => {
    const { client, seen } = calls()
    await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({ method: "session.prompt", params: { sessionID: "sc_1", id: "msg_1", text: "hello" } }),
      ),
    )
    expect(seen[0]).toBe('prompt:{"sessionID":"sc_1","id":"msg_1","text":"hello"}')
  })

  test("a retried prompt replays its recorded outcome instead of running twice", async () => {
    const log = await Effect.runPromise(
      CommandLog.make(join(mkdtempSync(join(tmpdir(), "supercode-remote-relay-")), "commands.db")),
    )
    const { client, seen } = calls()
    const prompt = frame({ method: "session.prompt", params: { sessionID: "sc_1", id: "msg_1", text: "hello" } })

    const first = await Effect.runPromise(RelayExecutor.execute(client, prompt, { log }))
    const second = await Effect.runPromise(RelayExecutor.execute(client, prompt, { log }))

    expect(first.ok).toBe(true)
    expect(seen.filter((entry) => entry.startsWith("prompt:"))).toHaveLength(1)
    expect(second).toEqual({ t: "res", id: "rq_1", ok: true, data: { inbox: "queued" } })
    await Effect.runPromise(log.close)
  })

  test("a refused prompt is recorded as unknown, not as failed", async () => {
    const log = await Effect.runPromise(
      CommandLog.make(join(mkdtempSync(join(tmpdir(), "supercode-remote-relay-")), "commands.db")),
    )
    const { client } = calls({ prompt: () => Promise.reject(new Error("connection refused")) })
    const answer = await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({ method: "session.prompt", params: { sessionID: "sc_1", id: "msg_1", text: "hello" } }),
        { log },
      ),
    )

    expect((answer as { error?: { code?: string } }).error?.code).toBe("local_error")
    // The call failed to arrive, so nothing ran and the log must not claim it did.
    expect((await Effect.runPromise(log.get("msg_1")))?.status).toBe("unknown")
    await Effect.runPromise(log.close)
  })

  test("a local failure is reported with the server's own words", async () => {
    const { client } = calls({ list: () => Promise.reject(new Error("session not found")) })
    const answer = await Effect.runPromise(RelayExecutor.execute(client, frame({ method: "session.list" })))
    expect(answer).toMatchObject({ ok: false, error: { code: "local_error", message: "session not found" } })
  })
})
