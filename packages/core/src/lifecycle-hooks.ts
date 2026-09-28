export * as LifecycleHooks from "./lifecycle-hooks.js"

import { ConfigHooks } from "@supercode/schema/config/hooks"
import { AppProcess } from "@supercode/util/process"
import { makeGlobalNode, Node } from "@supercode/util/effect/app-node"
import type { LayerNode } from "@supercode/util/effect/layer-node"
import { Context, Duration, Effect, Layer, Option, Schema } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Config } from "./config.js"
import { LocationServiceMap } from "./location-service-map.js"
import { SessionStore } from "./session/store.js"
import type { SessionSchema } from "./session/schema.js"

export type Event = ConfigHooks.Event

export interface Outcome {
  /** A handler blocked the action: exit code 2, or `decision: "block"` on stdout. */
  readonly blocked: boolean
  readonly reason?: string
  /** Text handlers returned to hand back to the model. */
  readonly context: readonly string[]
}

export interface RunInput {
  readonly event: Event
  /** Tool, agent or workflow name that handler matchers test. */
  readonly match?: string
  readonly sessionID?: SessionSchema.ID
  readonly directory: string
  readonly payload: Record<string, unknown>
}

export const none: Outcome = { blocked: false, context: [] }

const DEFAULT_TIMEOUT = 30_000
const OUTPUT_LIMIT = 64 * 1024

const Response = Schema.Struct({
  decision: Schema.optional(Schema.Literals(["block", "allow"])),
  reason: Schema.optional(Schema.String),
  context: Schema.optional(Schema.String),
})
const decodeResponse = Schema.decodeUnknownOption(Schema.fromJsonString(Response))

export function matches(matcher: string | undefined, name: string | undefined) {
  if (matcher === undefined || matcher === "" || matcher === "*") return true
  if (name === undefined) return false
  if (/^[\w.-]+(\|[\w.-]+)*$/.test(matcher)) return matcher.split("|").includes(name)
  return regex(matcher)?.test(name) ?? false
}

function regex(pattern: string) {
  try {
    return new RegExp(pattern)
  } catch {
    return undefined
  }
}

/** The configured handlers for one event, global config first, then project config. */
export const handlers = Effect.fn("LifecycleHooks.handlers")(function* (event: Event, match?: string) {
  const config = yield* Config.Service
  return (yield* config.entries())
    .flatMap((entry) => (entry.type === "document" ? (entry.info.hooks?.[event] ?? []) : []))
    .filter((handler) => matches(handler.matcher, match))
})

/**
 * Runs the event's handlers one at a time in the current Location. The first blocking handler stops the rest;
 * a handler that fails or times out is logged and ignored so a broken hook never wedges the session.
 */
export const run = Effect.fn("LifecycleHooks.run")(function* (input: RunInput) {
  const selected = yield* handlers(input.event, input.match)
  if (selected.length === 0) return none
  const processes = yield* AppProcess.Service
  const stdin = JSON.stringify({
    event: input.event,
    sessionID: input.sessionID,
    cwd: input.directory,
    ...input.payload,
  })
  const context: string[] = []
  for (const handler of selected) {
    const result = yield* processes
      .run(
        ChildProcess.make("bash", ["-c", resolveCommand(handler.command)], {
          cwd: input.directory,
          env: {
            SUPERCODE_HOOK_EVENT: input.event,
            SUPERCODE_PROJECT_DIR: input.directory,
            ...(input.sessionID ? { SUPERCODE_SESSION_ID: input.sessionID } : {}),
          },
          extendEnv: true,
        }),
        {
          stdin,
          timeout: Duration.millis(handler.timeout ?? DEFAULT_TIMEOUT),
          maxOutputBytes: OUTPUT_LIMIT,
          maxErrorBytes: OUTPUT_LIMIT,
        },
      )
      .pipe(Effect.option)
    if (Option.isNone(result)) {
      yield* Effect.logWarning("lifecycle hook failed to run", { event: input.event, command: handler.command })
      continue
    }
    const stdout = result.value.stdout.toString("utf8").trim()
    const stderr = result.value.stderr.toString("utf8").trim()
    if (result.value.exitCode === 2)
      return { blocked: true, reason: stderr || `Blocked by ${input.event} hook: ${handler.command}`, context }
    if (result.value.exitCode !== 0) {
      yield* Effect.logWarning("lifecycle hook exited with an error", {
        event: input.event,
        command: handler.command,
        exitCode: result.value.exitCode,
        stderr: stderr.slice(0, 500),
      })
      continue
    }
    const response = stdout.startsWith("{") ? Option.getOrUndefined(decodeResponse(stdout)) : undefined
    if (response?.context) context.push(response.context)
    if (response?.decision === "block")
      return { blocked: true, reason: response.reason ?? `Blocked by ${input.event} hook: ${handler.command}`, context }
    if (!response && stdout) context.push(stdout)
  }
  return { blocked: false, context }
})

// A command that starts with `supercode ` runs this binary, so hooks work without supercode on PATH.
function resolveCommand(command: string) {
  if (!command.startsWith("supercode ")) return command
  const entry = process.argv[1]
  const self = entry && /\.(ts|js)$/.test(entry) ? [process.execPath, entry] : [process.execPath]
  return [...self.map(quote), command.slice("supercode ".length)].join(" ")
}

function quote(value: string) {
  return `'${value.replaceAll("'", `'\\''`)}'`
}

export interface Interface {
  /** Runs the event's handlers in the Location of the given Session. */
  readonly forSession: (
    sessionID: SessionSchema.ID,
    input: Omit<RunInput, "sessionID" | "directory">,
  ) => Effect.Effect<Outcome>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/LifecycleHooks") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const store = yield* SessionStore.Service
    const locations = yield* LocationServiceMap.Service
    const processes = yield* AppProcess.Service
    return Service.of({
      forSession: Effect.fn("LifecycleHooks.forSession")(function* (sessionID, input) {
        const session = yield* store.get(sessionID)
        if (session === undefined) return none
        return yield* run({ ...input, sessionID, directory: session.location.directory }).pipe(
          Effect.provide(locations.get(session.location)),
          Effect.provideService(AppProcess.Service, processes),
          Effect.catch((cause) =>
            Effect.logWarning("lifecycle hooks unavailable", { event: input.event, cause }).pipe(Effect.as(none)),
          ),
        )
      }),
    })
  }),
)

export const node: LayerNode.Provider<Service, never, typeof Node.tags.values.global> = makeGlobalNode({
  service: Service,
  layer,
  deps: [SessionStore.node, LocationServiceMap.node, AppProcess.node],
})
