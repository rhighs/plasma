export * as SessionNativeImport from "./native-import.js"

import { createHash } from "node:crypto"
import { Agent } from "@supercode/schema/agent"
import { SessionNativeImport as SessionNativeImportSchema } from "@supercode/schema/session-native-import"
import { Model } from "@supercode/schema/model"
import { Money } from "@supercode/schema/money"
import { Provider } from "@supercode/schema/provider"
import { Session } from "../session.js"
import { SessionMessage } from "./message.js"
import { Context, DateTime, Effect, Layer, Schema } from "effect"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Location } from "../location.js"
import { Project } from "../project.js"
import { SessionTransfer } from "./transfer.js"

export const Source = SessionNativeImportSchema.Source
export type Source = SessionNativeImportSchema.Source
export type Capabilities = SessionNativeImportSchema.Capabilities
export type Preview = SessionNativeImportSchema.Preview

export class ParseError extends Schema.TaggedError<ParseError>()("SessionNativeImport.ParseError", {
  message: Schema.String,
}) {}

export interface Interface {
  readonly preview: (input: { source: Source; content: string }) => Effect.Effect<Preview, ParseError>
  readonly import: (input: {
    source: Source
    content: string
    location: Location.Ref
  }) => Effect.Effect<{ session: Session.Info; deduped: boolean }, ParseError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/SessionNativeImport") {}

export const capabilities: Capabilities = { nativeResume: false, contextHandoff: true }

type Turn = { role: "user" | "assistant"; text: string; time: number }

export type Parsed = {
  sourceID: string
  directory?: string
  model?: string
  turns: Turn[]
  omitted: { tools: number; attachments: number }
}

export function parse(source: Source, content: string): Parsed | undefined {
  const lines = content.split("\n").flatMap((line) => {
    if (!line.trim()) return []
    try {
      const val: unknown = JSON.parse(line)
      return isRecord(val) ? [val] : []
    } catch {
      return []
    }
  })
  const parsed = source === "claude" ? parseClaude(lines) : parseCodex(lines)
  if (!parsed.sourceID || parsed.turns.length === 0) return undefined
  return parsed
}

export function sessionID(source: Source, sourceID: string) {
  return Session.ID.make(`ses_native_${source}_${createHash("sha256").update(sourceID).digest("hex").slice(0, 24)}`)
}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const transfer = yield* SessionTransfer.Service
    const projects = yield* Project.Service

    const read = (source: Source, content: string) => {
      const parsed = parse(source, content)
      if (!parsed) return Effect.fail(new ParseError({ message: `No ${source} conversation found in this file` }))
      return Effect.succeed(parsed)
    }

    const preview = Effect.fn("SessionNativeImport.preview")(function* (input: { source: Source; content: string }) {
      const parsed = yield* read(input.source, input.content)
      const id = sessionID(input.source, parsed.sourceID)
      const existing = yield* sessions.get(id).pipe(Effect.option)
      const first = parsed.turns[0]!
      return {
        source: input.source,
        sourceID: parsed.sourceID,
        title: titleOf(parsed),
        directory: parsed.directory,
        messages: parsed.turns.length,
        bytes: Buffer.byteLength(input.content),
        created: first.time,
        updated: parsed.turns.at(-1)!.time,
        omitted: parsed.omitted,
        capabilities,
        sessionID: existing._tag === "Some" ? existing.value.id : undefined,
      } satisfies Preview
    })

    const run = Effect.fn("SessionNativeImport.import")(function* (input: {
      source: Source
      content: string
      location: Location.Ref
    }) {
      const parsed = yield* read(input.source, input.content)
      const id = sessionID(input.source, parsed.sourceID)
      const existing = yield* sessions.get(id).pipe(Effect.option)
      if (existing._tag === "Some") return { session: existing.value, deduped: true }
      const project = yield* projects.resolve(input.location.directory)
      const model = Model.Ref.make({
        id: Model.ID.make(parsed.model ?? "unknown"),
        providerID: Provider.ID.make(input.source),
      })
      const agent = Agent.ID.make("build")
      const first = parsed.turns[0]!
      const last = parsed.turns.at(-1)!
      const messages = parsed.turns.map((turn, idx): SessionMessage.Info => {
        const mid = SessionMessage.ID.make(`msg_native_${id.slice(-24)}_${String(idx).padStart(6, "0")}`)
        const time = DateTime.makeUnsafe(turn.time)
        if (turn.role === "user") return { id: mid, type: "user", text: turn.text, time: { created: time } }
        return {
          id: mid,
          type: "assistant",
          agent,
          model,
          content: [{ type: "text", text: turn.text }],
          finish: "stop",
          time: { created: time, completed: time },
        }
      })
      const session = yield* transfer
        .import({
          data: {
            info: {
              id,
              projectID: project.id,
              agent,
              model,
              cost: Money.USD.zero,
              tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
              time: { created: DateTime.makeUnsafe(first.time), updated: DateTime.makeUnsafe(last.time) },
              title: titleOf(parsed),
              location: input.location,
              metadata: {
                nativeImport: {
                  source: input.source,
                  sourceID: parsed.sourceID,
                  ...(parsed.directory ? { directory: parsed.directory } : {}),
                  capabilities,
                  omitted: parsed.omitted,
                },
              },
            },
            messages,
          },
          location: input.location,
        })
        .pipe(
          Effect.catchTag("SessionTransfer.ImportConflictError", () => sessions.get(id)),
          Effect.orDie,
        )
      return { session, deduped: false }
    })

    return Service.of({ preview, import: run })
  }),
)

export const node = makeGlobalNode({
  service: Service,
  layer,
  deps: [Session.node, SessionTransfer.node, Project.node],
})

const isRecord = (val: unknown): val is Record<string, unknown> =>
  typeof val === "object" && val !== null && !Array.isArray(val)

const str = (val: unknown) => (typeof val === "string" ? val : undefined)

const stamp = (val: unknown, fallback: number) => {
  const ms = typeof val === "string" ? Date.parse(val) : Number.NaN
  return Number.isNaN(ms) ? fallback : ms
}

const titleOf = (parsed: Parsed) => {
  const line = parsed.turns
    .find((turn) => turn.role === "user")
    ?.text.split("\n")[0]
    ?.trim()
  if (!line) return undefined
  return line.length > 80 ? `${line.slice(0, 77)}...` : line
}

function parseClaude(lines: Record<string, unknown>[]): Parsed {
  const out: Parsed = { sourceID: "", turns: [], omitted: { tools: 0, attachments: 0 } }
  lines.forEach((line, idx) => {
    if (!out.sourceID) out.sourceID = str(line.sessionId) ?? ""
    if (!out.directory) out.directory = str(line.cwd)
    if (line.type !== "user" && line.type !== "assistant") return
    if (line.isSidechain === true || line.isMeta === true) return
    const message = isRecord(line.message) ? line.message : undefined
    if (!message) return
    if (line.type === "assistant" && !out.model) out.model = str(message.model)
    const text = collect(message.content, out.omitted, ["text"], ["tool_use", "tool_result"], ["image", "document"])
    if (!text) return
    out.turns.push({ role: line.type, text, time: stamp(line.timestamp, idx) })
  })
  return out
}

function parseCodex(lines: Record<string, unknown>[]): Parsed {
  const out: Parsed = { sourceID: "", turns: [], omitted: { tools: 0, attachments: 0 } }
  lines.forEach((line, idx) => {
    const payload = isRecord(line.payload) ? line.payload : undefined
    if (!payload) return
    if (line.type === "session_meta") {
      out.sourceID = str(payload.id) ?? out.sourceID
      out.directory = str(payload.cwd) ?? out.directory
      return
    }
    if (line.type !== "response_item") return
    const kind = str(payload.type)
    if (kind === "function_call" || kind === "function_call_output" || kind === "local_shell_call") {
      out.omitted.tools += 1
      return
    }
    if (kind !== "message") return
    const role = payload.role
    if (role !== "user" && role !== "assistant") return
    const text = collect(payload.content, out.omitted, ["input_text", "output_text"], [], ["input_image"])
    if (!text || (role === "user" && /^\s*<(environment_context|user_instructions)>/.test(text))) return
    out.turns.push({ role, text, time: stamp(line.timestamp, idx) })
  })
  return out
}

function collect(
  content: unknown,
  omitted: { tools: number; attachments: number },
  textTypes: string[],
  toolTypes: string[],
  attachmentTypes: string[],
) {
  if (typeof content === "string") return content.trim()
  if (!Array.isArray(content)) return ""
  return content
    .flatMap((part: unknown) => {
      if (!isRecord(part)) return []
      const kind = str(part.type) ?? ""
      if (toolTypes.includes(kind)) omitted.tools += 1
      if (attachmentTypes.includes(kind)) omitted.attachments += 1
      const text = str(part.text)
      return textTypes.includes(kind) && text?.trim() ? [text.trim()] : []
    })
    .join("\n\n")
}
