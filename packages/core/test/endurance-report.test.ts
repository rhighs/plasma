import { describe, expect, test } from "bun:test"
import { Effect, Exit } from "effect"
import { EnduranceReport } from "@supercode/core/endurance-report"
import { Mcp } from "@supercode/core/mcp/index"

type Call = { server: string; name: string; args?: Record<string, unknown> }

const reply = (text: string, isError = false) =>
  ({ isError, content: [{ type: "text" as const, text }], server: "e", tool: "t" }) as unknown as Mcp.ToolResult

const input = (over: Partial<EnduranceReport.Input> = {}): EnduranceReport.Input => ({
  server: "endurance",
  board: "supercode",
  key: "draft-0001",
  title: "Save button does nothing",
  expected: "Saved",
  actual: "Nothing",
  steps: "click save",
  evidence: "{}",
  ...over,
})

const fake = (handler: (call: Call) => Mcp.ToolResult | Mcp.ToolCallError) => {
  const calls: Call[] = []
  const mcp = {
    callTool: (call: Call) => {
      calls.push(call)
      const out = handler(call)
      return out instanceof Mcp.ToolCallError ? Effect.fail(out) : Effect.succeed(out)
    },
  }
  return { mcp, calls }
}

const okay = (call: Call) =>
  call.name === "ticket_create"
    ? reply(JSON.stringify({ key: "END-77", title: call.args?.title }))
    : reply(
        JSON.stringify({
          ticket: { key: "END-77", title: call.args?.ref === "END-77" ? "Save button does nothing" : "" },
        }),
      )

describe("EnduranceReport", () => {
  test("redacts secrets from every field before anything is sent and reads the issue back", async () => {
    const { mcp, calls } = fake(okay)
    const res = await Effect.runPromise(
      EnduranceReport.file(
        mcp,
        input({
          expected: "token=abcdef123456 should work",
          actual: "Authorization: Bearer abcdefghijkl1234",
          steps: 'used sk-abcdefghijklmnop and postgres://user:pw@host/db password: "my long pass"',
          evidence: JSON.stringify({
            password: "hunter2",
            client_secret: "x1y2z3",
            note: "key AKIAABCDEFGHIJKLMNOP access_token=tok99 ",
          }),
        }),
      ),
    )
    expect(res).toEqual({ ref: "END-77", title: "Save button does nothing" })
    expect(calls.map((c) => c.name)).toEqual(["ticket_create", "ticket_get"])
    const sent = JSON.stringify(calls[0].args)
    for (const leak of [
      "abcdef123456",
      "abcdefghijkl1234",
      "sk-abcdefghijklmnop",
      "user:pw",
      "hunter2",
      "x1y2z3",
      "tok99",
      "long pass",
      "AKIAABCDEFGHIJKLMNOP",
    ])
      expect(sent).not.toContain(leak)
    expect(sent).toContain("[redacted]")
    expect(calls[0].args).toMatchObject({
      board: "supercode",
      type: "bug",
      idempotency_key: "supercode-report-draft-0001",
    })
  })

  test("a retry after a lost acknowledgement reuses the same idempotency key", async () => {
    let n = 0
    const { mcp, calls } = fake((call) => {
      if (call.name === "ticket_create" && n++ === 0)
        return new Mcp.ToolCallError({
          server: Mcp.ServerName.make("endurance"),
          tool: "ticket_create",
          message: "timeout",
        })
      return okay(call)
    })
    const first = await Effect.runPromiseExit(EnduranceReport.file(mcp, input()))
    expect(Exit.isFailure(first)).toBe(true)
    const second = await Effect.runPromise(EnduranceReport.file(mcp, input()))
    expect(second.ref).toBe("END-77")
    const keys = calls.filter((c) => c.name === "ticket_create").map((c) => c.args?.idempotency_key)
    expect(keys).toEqual(["supercode-report-draft-0001", "supercode-report-draft-0001"])
  })

  test("does not claim submission when Endurance rejects, returns no reference, or the issue cannot be verified", async () => {
    const rejected = fake(() => reply("nope", true))
    expect(Exit.isFailure(await Effect.runPromiseExit(EnduranceReport.file(rejected.mcp, input())))).toBe(true)

    const noRef = fake(() => reply("created"))
    const noRefExit = await Effect.runPromiseExit(EnduranceReport.file(noRef.mcp, input()))
    expect(Exit.isFailure(noRefExit)).toBe(true)
    expect(noRef.calls).toHaveLength(1)

    const other = fake((call) =>
      call.name === "ticket_create" ? reply('{"key":"END-9"}') : reply('{"title":"Something else"}'),
    )
    const otherExit = await Effect.runPromiseExit(EnduranceReport.file(other.mcp, input()))
    expect(Exit.isFailure(otherExit)).toBe(true)
  })

  test("an unknown server fails before any issue is created", async () => {
    const calls: Call[] = []
    const mcp = {
      callTool: (call: Call) => {
        calls.push(call)
        return Effect.fail(new Mcp.NotFoundError({ server: call.server } as never))
      },
    }
    const exit = await Effect.runPromiseExit(EnduranceReport.file(mcp, input({ server: "missing" })))
    expect(Exit.isFailure(exit)).toBe(true)
    expect(calls).toHaveLength(1)
  })
})
