import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { HarnessReadiness } from "@supercode/core/harness/readiness"
import { Harness } from "@supercode/schema/harness"

const codexResponse = JSON.stringify({
  jsonrpc: "2.0",
  id: "supercode-readiness",
  result: { serverInfo: { name: "codex" } },
})

const claudeHelp = [
  "--print",
  "--output-format",
  "--input-format",
  "--verbose",
  "--resume",
  "--permission-prompt-tool",
  "--include-partial-messages",
  "stream-json",
].join("\n")

const codexVersion = "codex 1.2.3"
const claudeVersion = "Claude Code 2.3.4"

const codexEvidence = {
  version: "1.2.3",
  authentication: "not-preflighted",
  capabilities: ["interaction-response"],
} as const satisfies Harness.ReadinessEvidence

const claudeEvidence = {
  version: "2.3.4",
  authentication: "not-preflighted",
  capabilities: ["interaction-response"],
} as const satisfies Harness.ReadinessEvidence

describe("HarnessReadiness", () => {
  test("reports a missing server-selected command without attempting a provider process", async () => {
    const commands: HarnessReadiness.Command[] = []
    const readiness = HarnessReadiness.make({
      locate: () => undefined,
      execute: (command) =>
        Effect.sync(() => {
          commands.push(command)
          return { state: "completed", output: codexResponse } as const
        }),
    })

    expect(
      await Effect.runPromise(readiness.probe({ provider: "codex", executable: "/server/private/codex" })),
    ).toEqual({ state: "missing" })
    expect(commands).toEqual([])
  })

  test("qualifies Codex's observed-version response adapter contract without preflighting auth, model, or a provider request", async () => {
    const commands: HarnessReadiness.Command[] = []
    const readiness = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: (command) =>
        Effect.sync(() => {
          commands.push(command)
          return { state: "completed", output: command.args[0] === "--version" ? codexVersion : codexResponse } as const
        }),
    })

    const result = await Effect.runPromise(readiness.probe({ provider: "codex", executable: "/server/private/codex" }))

    expect(result).toEqual({ state: "ready", protocol: "codex-app-server", evidence: codexEvidence })
    expect(commands).toEqual([
      { executable: "/server/private/codex", args: ["--version"], completion: "exit" },
      {
        executable: "/server/private/codex",
        args: ["app-server"],
        completion: "initialize-response",
        stdin: expect.stringContaining('"method":"initialize"'),
      },
    ])
    expect(JSON.stringify(result)).not.toContain("/server/private")
    expect(JSON.stringify(result)).not.toContain("profile")
    if (result.state !== "ready") throw new Error("expected ready")
    expect(result.evidence?.capabilities).toEqual(["interaction-response"])
  })

  test("reports an incompatible Claude command surface without guessing a CLI version range", async () => {
    const readiness = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: (command) =>
        Effect.succeed({
          state: "completed",
          output: command.args[0] === "--version" ? claudeVersion : "--print\n--output-format\nstream-json",
        }),
    })

    expect(
      await Effect.runPromise(readiness.probe({ provider: "claude", executable: "/server/private/claude" })),
    ).toEqual({ state: "incompatible" })
  })

  test("qualifies Claude's observed-version response adapter contract from its required entrypoint flags", async () => {
    const commands: HarnessReadiness.Command[] = []
    const readiness = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: (command) =>
        Effect.sync(() => {
          commands.push(command)
          return {
            state: "completed",
            output: command.args[0] === "--version" ? claudeVersion : claudeHelp,
            exitCode: 0,
          } as const
        }),
    })

    const result = await Effect.runPromise(
      readiness.probe({ provider: "claude", executable: "/server/private/claude" }),
    )
    expect(result).toEqual({ state: "ready", protocol: "claude-stream-json", evidence: claudeEvidence })
    expect(commands).toEqual([
      { executable: "/server/private/claude", args: ["--version"], completion: "exit" },
      { executable: "/server/private/claude", args: ["--help"], completion: "exit" },
    ])
    if (result.state !== "ready") throw new Error("expected ready")
    expect(result.evidence?.capabilities).toEqual(["interaction-response"])
  })

  test("reports an unusable command when the bounded probe times out, truncates output, or exits unsuccessfully", async () => {
    const timeout = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: () => Effect.succeed({ state: "timed-out" }),
    })
    const failed = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: () => Effect.succeed({ state: "completed", output: claudeHelp, exitCode: 1 }),
    })
    const unavailable = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: () => Effect.fail(new Error("Unable to start controlled command")),
    })
    const oversized = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: () => Effect.succeed({ state: "completed", output: codexResponse, truncated: true }),
    })

    expect(await Effect.runPromise(timeout.probe({ provider: "codex", executable: "/server/private/codex" }))).toEqual({
      state: "unusable",
    })
    expect(await Effect.runPromise(failed.probe({ provider: "claude", executable: "/server/private/claude" }))).toEqual(
      { state: "unusable" },
    )
    expect(
      await Effect.runPromise(unavailable.probe({ provider: "codex", executable: "/server/private/codex" })),
    ).toEqual({ state: "unusable" })
    expect(
      await Effect.runPromise(oversized.probe({ provider: "codex", executable: "/server/private/codex" })),
    ).toEqual({ state: "unusable" })
  })

  test("does not treat an unversioned command as a supported provider protocol", async () => {
    const commands: HarnessReadiness.Command[] = []
    const readiness = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: (command) =>
        Effect.sync(() => {
          commands.push(command)
          return { state: "completed", output: "development build" } as const
        }),
    })

    expect(
      await Effect.runPromise(readiness.probe({ provider: "codex", executable: "/server/private/codex" })),
    ).toEqual({ state: "incompatible" })
    expect(commands).toEqual([{ executable: "/server/private/codex", args: ["--version"], completion: "exit" }])
  })

  test("reports explicit server-side authentication failure without exposing the diagnostic", async () => {
    const readiness = HarnessReadiness.make({
      locate: (executable) => executable,
      execute: () => Effect.succeed({ state: "completed", output: "Authentication required", exitCode: 1 }),
    })

    expect(
      await Effect.runPromise(readiness.probe({ provider: "claude", executable: "/server/private/claude" })),
    ).toEqual({ state: "authentication-required" })
  })
})
