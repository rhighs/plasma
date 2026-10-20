export * as HarnessReadiness from "./readiness.js"

import { Context, Effect, Layer, Option, Stream } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Harness } from "@supercode/schema/harness"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { AppProcess } from "@supercode/util/process"
import { HarnessEnvironment } from "./environment.js"
import { CodexFrameDecoder } from "./providers/codex/framing.js"
import { which } from "../util/which.js"

const timeout = "2 seconds"
const maxOutputBytes = 64 * 1024
const maxErrorBytes = 16 * 1024
const initializationID = "supercode-readiness"
const encoder = new TextEncoder()

/** Server-private command data. It never crosses a Protocol or client boundary. */
export interface Command {
  readonly executable: string
  readonly args: readonly string[]
  readonly stdin?: string
  /** Wait for a normal exit or for the first matching JSON-RPC response. */
  readonly completion: "exit" | "initialize-response"
}

/** A bounded command result used only by the probe implementation and its test seam. */
export type CommandResult =
  | {
      readonly state: "completed"
      readonly output: string
      readonly exitCode?: number
      readonly truncated?: boolean
    }
  | { readonly state: "timed-out" }

export interface Input {
  readonly provider: Harness.Provider
  /** The effective server-selected executable; profile and environment do not enter this API. */
  readonly executable: string
}

export interface Dependencies {
  /** Resolve only on the server, before a bounded provider-specific probe. */
  readonly locate?: (executable: string) => string | undefined
  /** Injectable execution seam; production owns the child process implementation below. */
  readonly execute: (command: Command) => Effect.Effect<CommandResult, unknown>
}

export interface Interface {
  readonly probe: (input: Input) => Effect.Effect<Harness.Readiness>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessReadiness") {}

/**
 * Checks a server-selected CLI version plus the documented protocol entrypoint:
 * Codex app-server's JSON-RPC initialize request or Claude Code's stream-JSON
 * command surface. Neither route submits a model prompt or starts provider
 * authentication. The interaction-response label is an adapter contract, not
 * evidence that a provider interaction occurred: Codex verifies only the
 * JSON-RPC initialization exchange, while Claude exposes the exact
 * permission-prompt tool switch used by the owned command. Both adapters use
 * a correlated response only after a real provider request arrives.
 */
export function make(dependencies: Dependencies): Interface {
  const locate = dependencies.locate ?? ((executable) => which(executable))

  return {
    probe: Effect.fn("HarnessReadiness.probe")(function* (input) {
      const executable = locate(input.executable)
      if (!executable) return { state: "missing" } as const
      return yield* Effect.gen(function* () {
        const version = versionReadiness(yield* dependencies.execute(versionCommand(executable)))
        if (typeof version !== "string") return version
        const protocol = yield* dependencies.execute(command(input.provider, executable))
        return readiness(input.provider, protocol, version)
      }).pipe(Effect.catch(() => Effect.succeed({ state: "unusable" } as const)))
    }),
  }
}

function versionCommand(executable: string): Command {
  return { executable, args: ["--version"], completion: "exit" }
}

function command(provider: Harness.Provider, executable: string): Command {
  if (provider === "claude") {
    return { executable, args: ["--help"], completion: "exit" }
  }
  return {
    executable,
    args: ["app-server"],
    stdin:
      JSON.stringify({
        jsonrpc: "2.0",
        id: initializationID,
        method: "initialize",
        params: {
          clientInfo: { name: "supercode", title: "Supercode", version: "0.1.0" },
          capabilities: { experimentalApi: true },
        },
      }) + "\n",
    completion: "initialize-response",
  }
}

function readiness(
  provider: Harness.Provider,
  result: CommandResult,
  version: Harness.ProviderVersion,
): Harness.Readiness {
  if (result.state !== "completed") return { state: "unusable" }
  const failure = completedFailure(result)
  if (failure) return failure
  if (provider === "claude") {
    return claudeReady(result.output) ? ready("claude-stream-json", version, provider) : { state: "incompatible" }
  }
  return codexReady(result.output) ? ready("codex-app-server", version, provider) : { state: "incompatible" }
}

function versionReadiness(result: CommandResult): Harness.ProviderVersion | Harness.Readiness {
  if (result.state !== "completed") return { state: "unusable" }
  const failure = completedFailure(result)
  if (failure) return failure
  const match = result.output.match(/\bv?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)\b/)
  if (!match?.[1]) return { state: "incompatible" }
  return Harness.ProviderVersion.make(match[1])
}

function completedFailure(
  result: Extract<CommandResult, { readonly state: "completed" }>,
): Harness.Readiness | undefined {
  if (authenticationRequired(result.output)) return { state: "authentication-required" }
  if (result.truncated || (result.exitCode !== undefined && result.exitCode !== 0)) return { state: "unusable" }
}

function ready(
  protocol: Harness.Protocol,
  version: Harness.ProviderVersion,
  provider: Harness.Provider,
): Harness.Readiness {
  return {
    state: "ready",
    protocol,
    evidence: {
      version,
      authentication: "not-preflighted",
      capabilities: protocolCapabilities[provider],
    },
  }
}

const protocolCapabilities: Readonly<Record<Harness.Provider, readonly Harness.ProtocolCapability[]>> = {
  // The readiness checks qualify only the response transport: Codex's
  // bidirectional JSON-RPC entrypoint and Claude's explicit
  // --permission-prompt-tool surface. They do not exercise resume, steer, or
  // worker observation, so those controls must not be advertised here.
  codex: ["interaction-response"],
  claude: ["interaction-response"],
}

/** Only explicit provider-authentication diagnostics change this status. */
function authenticationRequired(output: string) {
  return /\b(?:authentication (?:is )?required|not authenticated|login required|please log in|unauthorized|invalid api key)\b/i.test(
    output,
  )
}

function claudeReady(output: string) {
  return [
    "--print",
    "--output-format",
    "--input-format",
    "--verbose",
    "--resume",
    "--permission-prompt-tool",
    "--include-partial-messages",
    "stream-json",
  ].every((flag) => output.includes(flag))
}

function codexReady(output: string) {
  try {
    const parsed: unknown = JSON.parse(output)
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return false
    const frame = parsed as Record<string, unknown>
    return frame.id === initializationID && frame.error === undefined && frame.result !== undefined
  } catch {
    return false
  }
}

function execute(processes: AppProcess.Interface, command: Command): Effect.Effect<CommandResult> {
  if (command.completion === "exit") return exit(processes, command)
  return response(processes, command)
}

function exit(processes: AppProcess.Interface, command: Command): Effect.Effect<CommandResult> {
  return processes
    .run(
      ChildProcess.make(command.executable, [...command.args], {
        env: HarnessEnvironment.child(),
        extendEnv: false,
        stdin: "ignore",
      }),
      { timeout, maxOutputBytes, maxErrorBytes },
    )
    .pipe(
      Effect.map((result) => ({
        state: "completed" as const,
        output: result.stdout.toString("utf8"),
        exitCode: result.exitCode,
        truncated: result.stdoutTruncated || result.stderrTruncated,
      })),
      Effect.catch(() => Effect.succeed({ state: "timed-out" } as const)),
    )
}

function response(processes: AppProcess.Interface, command: Command): Effect.Effect<CommandResult> {
  return Effect.scoped(
    Effect.gen(function* () {
      const handle = yield* processes.spawn(
        ChildProcess.make(command.executable, [...command.args], {
          env: HarnessEnvironment.child(),
          extendEnv: false,
          stdin: Stream.make(encoder.encode(command.stdin ?? "")),
        }),
      )
      yield* AppProcess.collectStream(handle.stderr, maxErrorBytes).pipe(Effect.forkScoped)
      const decoder = new CodexFrameDecoder()
      let outputBytes = 0
      let outputTruncated = false
      const frame = yield* handle.stdout.pipe(
        Stream.decodeText,
        Stream.takeWhile((chunk) => {
          outputBytes += encoder.encode(chunk).byteLength
          outputTruncated = outputBytes > maxOutputBytes
          return !outputTruncated
        }),
        Stream.map((chunk) => decoder.push(chunk)),
        Stream.flatMap((frames) => Stream.fromIterable(frames)),
        Stream.filter((candidate) => candidate.kind === "response" && candidate.id === initializationID),
        Stream.take(1),
        Stream.runHead,
        Effect.timeoutOption(timeout),
      )
      if (outputTruncated) return { state: "completed", output: "", truncated: true } as const
      if (Option.isNone(frame)) return { state: "timed-out" } as const
      if (Option.isNone(frame.value)) return { state: "completed", output: "" } as const
      return { state: "completed", output: JSON.stringify(frame.value) } as const
    }),
  ).pipe(Effect.catch(() => Effect.succeed({ state: "timed-out" } as const)))
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const processes = yield* AppProcess.Service
    return Service.of(
      make({
        execute: (command) => execute(processes, command),
      }),
    )
  }),
)

export const node = makeGlobalNode({ service: Service, layer, deps: [AppProcess.node] })
