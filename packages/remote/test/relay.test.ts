import { CommandLog } from "@supercode/remote/command-log"
import { RelayExecutor } from "@supercode/remote/relay"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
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
      diff: (input: unknown) => {
        seen.push(`diff:${JSON.stringify(input)}`)
        return (
          overrides.diff?.() ?? Promise.resolve([{ file: "src/a.ts", additions: 1, deletions: 0, status: "modified" }])
        )
      },
    },
    permission: {
      list: (input: unknown) => {
        seen.push(`permission.list:${JSON.stringify(input)}`)
        return overrides["permission.list"]?.() ?? Promise.resolve([{ id: "per_1", sessionID: "sc_1" }])
      },
      reply: (input: unknown) => {
        seen.push(`permission.reply:${JSON.stringify(input)}`)
        return overrides["permission.reply"]?.() ?? Promise.resolve(undefined)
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

const frame = (over: Partial<RemoteFrame.Request> = {}): RemoteFrame.Request => ({
  t: "req",
  id: "rq_1",
  method: "session.list",
  params: {},
  ...over,
})

const failureCode = (answer: RemoteFrame.Response): string | undefined => (answer.ok ? undefined : answer.error.code)

describe("relay executor", () => {
  test("an unimplemented method is refused rather than guessed at", async () => {
    const { client } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(client, frame({ method: "session.create", params: { machine_id: "mch_1" } })),
    )
    expect(answer).toEqual({
      t: "res",
      id: "rq_1",
      ok: false,
      error: { code: "unsupported", message: "session.create is not served by this connector yet" },
    })
  })

  test("a method that needs a session id says so instead of calling the server", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(RelayExecutor.execute(client, frame({ method: "session.interrupt" })))
    expect(failureCode(answer)).toBe("invalid_request")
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

    expect(failureCode(answer)).toBe("local_error")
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

describe("relay executor: the transcript, diff and approval reads", () => {
  test("a diff read maps its turn range onto the local endpoint's own parameters", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({ method: "session.diff", params: { sessionID: "sc_1", from: "msg_1", to: "msg_9", context: 3 } }),
      ),
    )

    expect(seen).toEqual(['diff:{"sessionID":"sc_1","from":"msg_1","to":"msg_9","context":3}'])
    expect(answer).toMatchObject({ ok: true, data: [{ file: "src/a.ts" }] })
  })

  test("a diff boundary of the wrong kind is refused, not dropped", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(client, frame({ method: "session.diff", params: { sessionID: "sc_1", from: 42 } })),
    )

    expect(failureCode(answer)).toBe("invalid_request")
    expect(seen).toEqual([])
  })

  test("the messages read passes the whole filter through, including its type", async () => {
    const { client, seen } = calls()
    await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({ method: "session.messages", params: { sessionID: "sc_1", order: "desc", type: "user", limit: 20 } }),
      ),
    )

    expect(seen).toEqual(['messages:{"sessionID":"sc_1","limit":20,"order":"desc","type":"user"}'])
  })

  test("a pending approval is read for the session it belongs to", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(client, frame({ method: "session.permission.list", params: { sessionID: "sc_1" } })),
    )

    expect(seen).toEqual(['permission.list:{"sessionID":"sc_1"}'])
    expect(answer).toMatchObject({ ok: true, data: [{ id: "per_1" }] })
  })

  test("a reply carries a decision, and a void result is null rather than missing", async () => {
    const { client, seen } = calls()
    const answer = await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({
          method: "session.permission.reply",
          params: { sessionID: "sc_1", requestID: "per_1", decision: "once" },
        }),
      ),
    )

    // The local payload field is `decision`, and the frame must carry `data`
    // for the control plane's frame schema to admit it.
    expect(seen).toEqual(['permission.reply:{"sessionID":"sc_1","requestID":"per_1","decision":"once"}'])
    expect(answer).toEqual({ t: "res", id: "rq_1", ok: true, data: null })
  })

  test("a reply with free text passes it through", async () => {
    const { client, seen } = calls()
    await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({
          method: "session.permission.reply",
          params: { sessionID: "sc_1", requestID: "per_1", decision: "reject", message: "not this file" },
        }),
      ),
    )

    expect(seen).toEqual([
      'permission.reply:{"sessionID":"sc_1","requestID":"per_1","decision":"reject","message":"not this file"}',
    ])
  })

  test("a reply that is not a decision is refused before anything runs", async () => {
    const { client, seen } = calls()
    for (const decision of [undefined, "yes", "reply"]) {
      const answer = await Effect.runPromise(
        RelayExecutor.execute(
          client,
          frame({ method: "session.permission.reply", params: { sessionID: "sc_1", requestID: "per_1", decision } }),
        ),
      )
      expect(failureCode(answer)).toBe("invalid_request")
    }
    // Free text of the wrong kind is refused too: dropping it would silently
    // drop the user's words from the decision.
    const text = await Effect.runPromise(
      RelayExecutor.execute(
        client,
        frame({
          method: "session.permission.reply",
          params: { sessionID: "sc_1", requestID: "per_1", decision: "reject", message: 42 },
        }),
      ),
    )
    expect((text as { error?: { code?: string } }).error?.code).toBe("invalid_request")
    expect(seen).toEqual([])
  })

  test("a retried reply replays the recorded outcome instead of settling twice", async () => {
    const log = await Effect.runPromise(
      CommandLog.make(join(mkdtempSync(join(tmpdir(), "supercode-remote-relay-")), "commands.db")),
    )
    const { client, seen } = calls()
    const reply = frame({
      method: "session.permission.reply",
      idem: "cmd_1",
      params: { sessionID: "sc_1", requestID: "per_1", decision: "always" },
    })

    const first = await Effect.runPromise(RelayExecutor.execute(client, reply, { log }))
    const second = await Effect.runPromise(RelayExecutor.execute(client, reply, { log }))

    // The local permission store refuses a second answer to one request, so a
    // retry must not reach it at all.
    expect(seen.filter((entry) => entry.startsWith("permission.reply:"))).toHaveLength(1)
    expect(second).toEqual(first)
    expect((await Effect.runPromise(log.get("cmd_1")))?.status).toBe("done")
    await Effect.runPromise(log.close)
  })

  test("an idempotency key reused across commands is refused, not answered with the other command's outcome", async () => {
    const log = await Effect.runPromise(
      CommandLog.make(join(mkdtempSync(join(tmpdir(), "supercode-remote-relay-")), "commands.db")),
    )
    const { client, seen } = calls()
    const prompt = frame({
      method: "session.prompt",
      idem: "cmd_1",
      params: { sessionID: "sc_1", text: "hello" },
    })
    await Effect.runPromise(RelayExecutor.execute(client, prompt, { log }))

    const reply = frame({
      method: "session.permission.reply",
      idem: "cmd_1",
      params: { sessionID: "sc_1", requestID: "per_1", decision: "once" },
    })
    const answer = await Effect.runPromise(RelayExecutor.execute(client, reply, { log }))

    expect(failureCode(answer)).toBe("invalid_request")
    expect(seen.filter((entry) => entry.startsWith("permission.reply:"))).toHaveLength(0)
    await Effect.runPromise(log.close)
  })
})
