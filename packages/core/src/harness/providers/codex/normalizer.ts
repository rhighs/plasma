import { Harness } from "@supercode/schema/harness"
import { NonNegativeInt } from "@supercode/schema/schema"
import type { Event } from "@supercode/schema/event"
import type { SessionID } from "@supercode/schema/session-id"
import type { Frame } from "./framing.js"

/** The only Codex app-server protocol this parser understands. */
export const CodexProtocol = { v2: "codex-app-server-v2" } as const

export type SupportedProtocol = (typeof CodexProtocol)[keyof typeof CodexProtocol]

export interface NormalizerContext {
  readonly sessionID: SessionID
  readonly launchID: Harness.LaunchID
  readonly runID: Harness.RunID
  /** Supplied by the version probe; unknown versions produce no durable facts. */
  readonly protocol: string
  readonly threadID?: string
  /** The thread came from a prior settled harness conversation. */
  readonly conversationKnown?: boolean
  readonly turnID?: string
  readonly nextTranscriptOrdinal: typeof NonNegativeInt.Type
}

export type Fact =
  | {
      readonly event: typeof Harness.Event.Conversation.Identified
      readonly data: Event.Data<typeof Harness.Event.Conversation.Identified>
    }
  | {
      readonly event: typeof Harness.Event.Run.DispatchAcknowledged
      readonly data: Event.Data<typeof Harness.Event.Run.DispatchAcknowledged>
    }
  | {
      readonly event: typeof Harness.Event.Run.Terminalized
      readonly data: Event.Data<typeof Harness.Event.Run.Terminalized>
    }
  | {
      readonly event: typeof Harness.Event.Transcript.Appended
      readonly data: Event.Data<typeof Harness.Event.Transcript.Appended>
    }
  | {
      readonly event: typeof Harness.Event.Interaction.Requested
      readonly data: Event.Data<typeof Harness.Event.Interaction.Requested>
    }
  | {
      readonly event: typeof Harness.Event.Work.Observed
      readonly data: Event.Data<typeof Harness.Event.Work.Observed>
    }
  | {
      readonly event: typeof Harness.Event.Work.Settled
      readonly data: Event.Data<typeof Harness.Event.Work.Settled>
    }

/**
 * Process-local reply routing data. It is deliberately not a durable fact or
 * public read-model field, and never contains the user's eventual response.
 */
export interface InteractionCorrelation {
  readonly interactionID: Harness.InteractionID
  readonly providerRequestID: string | number
  readonly threadID: string
}

export interface Result {
  readonly facts: readonly Fact[]
  readonly correlation?: InteractionCorrelation
  readonly diagnostic?: "unsupported-protocol"
}

export interface Snapshot {
  readonly threadID?: string
  readonly turnID?: string
  readonly nextTranscriptOrdinal: typeof NonNegativeInt.Type
}

/**
 * Pure protocol state: it decodes neither child streams nor owns a process.
 * A launch coordinator supplies the correlation envelope and publishes these
 * facts through the Harness event bus after its own admission checks.
 */
export class CodexNormalizer {
  #threadID: string | undefined
  #turnID: string | undefined
  #nextTranscriptOrdinal: number
  #conversationObserved = false
  #dispatchAcknowledged = false
  #terminalized = false
  readonly #knownThreads = new Set<string>()
  readonly #observedWork = new Set<string>()
  readonly #settledWork = new Set<string>()
  readonly #assistantText = new Map<string, string>()
  readonly #reasoningText = new Map<string, string>()

  constructor(private readonly context: NormalizerContext) {
    this.#threadID = context.threadID
    this.#turnID = context.turnID
    this.#nextTranscriptOrdinal = context.nextTranscriptOrdinal
    this.#conversationObserved = context.conversationKnown ?? false
    if (context.threadID) this.#knownThreads.add(context.threadID)
  }

  normalize(frame: Frame): Result {
    if (!this.supported()) return unsupported()
    if (frame.kind === "response") return { facts: [] }
    if (frame.kind === "request") return this.request(frame)
    return this.notification(frame)
  }

  /** Normalizes a thread/start or thread/resume RPC result. */
  observeThread(threadID: string): Result {
    if (!this.supported()) return unsupported()
    if ((this.#threadID && threadID !== this.#threadID) || this.#conversationObserved) return { facts: [] }
    this.#threadID = threadID
    this.#knownThreads.add(threadID)
    this.#conversationObserved = true
    return {
      facts: [
        {
          event: Harness.Event.Conversation.Identified,
          data: {
            sessionID: this.context.sessionID,
            conversation: { id: conversationID(threadID), provider: "codex" },
          },
        },
      ],
    }
  }

  /** Normalizes a successful turn/start RPC result or its later notification. */
  acknowledgeTurn(turnID?: string): Result {
    if (!this.supported()) return unsupported()
    if (this.#dispatchAcknowledged || (this.#turnID && turnID && turnID !== this.#turnID)) return { facts: [] }
    if (turnID) this.#turnID = turnID
    this.#dispatchAcknowledged = true
    return {
      facts: [
        {
          event: Harness.Event.Run.DispatchAcknowledged,
          data: { sessionID: this.context.sessionID, launchID: this.context.launchID, runID: this.context.runID },
        },
      ],
    }
  }

  snapshot(): Snapshot {
    return {
      ...(this.#threadID === undefined ? {} : { threadID: this.#threadID }),
      ...(this.#turnID === undefined ? {} : { turnID: this.#turnID }),
      nextTranscriptOrdinal: NonNegativeInt.make(this.#nextTranscriptOrdinal),
    }
  }

  private supported() {
    return this.context.protocol === CodexProtocol.v2
  }

  private request(frame: Extract<Frame, { kind: "request" }>): Result {
    const threadID = threadIDFrom(frame.params)
    if (!threadID || !this.#knownThreads.has(threadID)) return { facts: [] }
    const requested = interaction(frame.method, frame.id, this.context.runID)
    if (!requested) return { facts: [] }
    return {
      facts: [
        {
          event: Harness.Event.Interaction.Requested,
          data: { sessionID: this.context.sessionID, interaction: requested },
        },
      ],
      correlation: { interactionID: requested.id, providerRequestID: frame.id, threadID },
    }
  }

  private notification(frame: Extract<Frame, { kind: "notification" }>): Result {
    if (frame.method === "thread/started") {
      const threadID = threadIDFrom(frame.params)
      return threadID ? this.observeThread(threadID) : { facts: [] }
    }
    if (frame.method === "turn/started") {
      if (!matchesPrimaryThread(frame.params, this.#threadID)) return { facts: [] }
      return this.acknowledgeTurn(turnIDFrom(frame.params))
    }
    if (frame.method === "turn/completed" || frame.method === "turn/aborted") {
      return this.turnTerminal(frame.method, frame.params)
    }
    if (frame.method === "item/agentMessage/delta") return this.delta("output", frame.params)
    if (frame.method === "item/reasoning/summaryTextDelta" || frame.method === "item/reasoning/textDelta") {
      return this.delta("reasoning", frame.params)
    }
    if (frame.method === "item/started" || frame.method === "item/completed") {
      return this.item(frame.method, frame.params)
    }
    return { facts: [] }
  }

  private turnTerminal(method: "turn/completed" | "turn/aborted", params: unknown): Result {
    if (!matchesPrimaryThread(params, this.#threadID) || this.#terminalized) return { facts: [] }
    const turnID = turnIDFrom(params)
    if (this.#turnID && turnID && turnID !== this.#turnID) return { facts: [] }
    if (turnID) this.#turnID = turnID
    this.#terminalized = true
    return {
      facts: [
        {
          event: Harness.Event.Run.Terminalized,
          data: {
            sessionID: this.context.sessionID,
            runID: this.context.runID,
            status: terminalStatus(method, params),
          },
        },
      ],
    }
  }

  private delta(kind: "output" | "reasoning", params: unknown): Result {
    if (!matchesPrimaryThread(params, this.#threadID)) return { facts: [] }
    const record = asRecord(params)
    const text = string(record?.delta)
    if (text === undefined) return { facts: [] }
    const itemID = string(record?.itemId)
    if (itemID) this.texts(kind).set(itemID, `${this.texts(kind).get(itemID) ?? ""}${text}`)
    return { facts: [this.transcript(kind, text)] }
  }

  private item(method: "item/started" | "item/completed", params: unknown): Result {
    const item = asRecord(asRecord(params)?.item)
    if (!item) return { facts: [] }
    const primary = matchesPrimaryThread(params, this.#threadID)
    const work = isWork(item)
    if (!primary && !work) return { facts: [] }
    const facts = [...(primary ? this.completedText(method, item) : []), ...this.work(method, item)]
    return { facts }
  }

  private completedText(method: "item/started" | "item/completed", item: Record<string, unknown>): readonly Fact[] {
    if (method !== "item/completed") return []
    const itemID = string(item.id)
    const type = string(item.type)
    if (!itemID || type === undefined) return []
    if (type === "agentMessage") return this.snapshotText("output", itemID, string(item.text))
    if (type !== "reasoning") return []
    const summary = Array.isArray(item.summary)
      ? item.summary
          .flatMap((part) => (typeof part === "string" ? [part] : [string(asRecord(part)?.text) ?? ""]))
          .filter(Boolean)
          .join("\n")
      : undefined
    return this.snapshotText("reasoning", itemID, summary)
  }

  private snapshotText(kind: "output" | "reasoning", itemID: string, text: string | undefined): readonly Fact[] {
    if (text === undefined) return []
    const previous = this.texts(kind).get(itemID) ?? ""
    this.texts(kind).set(itemID, text)
    if (text === previous || previous.startsWith(text)) return []
    return [this.transcript(kind, text.startsWith(previous) ? text.slice(previous.length) : text)]
  }

  private work(method: "item/started" | "item/completed", item: Record<string, unknown>): readonly Fact[] {
    const itemID = string(item.id)
    if (!itemID || !isWork(item)) return []
    childThreadIDs(item).forEach((threadID) => this.#knownThreads.add(threadID))
    const id = workID(this.context.runID, itemID)
    const facts: Fact[] = []
    if (!this.#observedWork.has(id)) {
      this.#observedWork.add(id)
      facts.push({
        event: Harness.Event.Work.Observed,
        data: {
          sessionID: this.context.sessionID,
          work: { id, runID: this.context.runID, title: "Codex subagent", status: "running" },
        },
      })
    }
    const status = method === "item/completed" ? workStatus(item) : undefined
    if (!status || this.#settledWork.has(id)) return facts
    this.#settledWork.add(id)
    facts.push({
      event: Harness.Event.Work.Settled,
      data: { sessionID: this.context.sessionID, workID: id, status },
    })
    return facts
  }

  private transcript(kind: Harness.TranscriptEntry["kind"], text: string): Fact {
    const bounded = text.length <= 65_536 ? text : `${text.slice(0, 65_533)}...`
    const ordinal = NonNegativeInt.make(this.#nextTranscriptOrdinal)
    this.#nextTranscriptOrdinal += 1
    return {
      event: Harness.Event.Transcript.Appended,
      data: {
        sessionID: this.context.sessionID,
        transcript: { runID: this.context.runID, ordinal, kind, text: bounded },
      },
    }
  }

  private texts(kind: "output" | "reasoning") {
    return kind === "output" ? this.#assistantText : this.#reasoningText
  }
}

function unsupported(): Result {
  return { facts: [], diagnostic: "unsupported-protocol" }
}

function interaction(
  method: string,
  requestID: string | number,
  runID: Harness.RunID,
): Harness.InteractionRequest | undefined {
  const id = Harness.InteractionID.make(`hint_codex_${encode(runID)}_${encode(String(requestID))}`)
  if (method === "item/commandExecution/requestApproval") {
    return { id, runID, kind: "permission", prompt: "Codex requests command approval." }
  }
  if (method === "item/fileChange/requestApproval") {
    return { id, runID, kind: "permission", prompt: "Codex requests file-change approval." }
  }
  if (method === "item/permissions/requestApproval") {
    return { id, runID, kind: "permission", prompt: "Codex requests permission approval." }
  }
  if (method === "item/tool/requestUserInput") {
    return { id, runID, kind: "question", prompt: "Codex requests user input." }
  }
  if (method === "mcpServer/elicitation/request") {
    return { id, runID, kind: "approval", prompt: "Codex requests approval." }
  }
}

function isWork(item: Record<string, unknown>) {
  const type = string(item.type)
  if (type === "subAgentActivity") return true
  if (type !== "collabAgentToolCall") return false
  const tool = string(item.tool)
  return tool === "spawnAgent" || tool === "resumeAgent"
}

function childThreadIDs(item: Record<string, unknown>) {
  const receiverIDs = Array.isArray(item.receiverThreadIds)
    ? item.receiverThreadIds
    : Array.isArray(item.receiver_thread_ids)
      ? item.receiver_thread_ids
      : []
  const states = asRecord(item.agentsStates) ?? asRecord(item.agents_states)
  return [
    string(item.agentThreadId),
    string(item.agent_thread_id),
    ...receiverIDs.filter((value): value is string => typeof value === "string"),
    ...Object.keys(states ?? {}),
  ].filter((value): value is string => value !== undefined)
}

function workStatus(item: Record<string, unknown>): "failed" | "settled" | undefined {
  const kind = string(item.kind)?.toLowerCase()
  if (kind === "interrupted") return "failed"
  const status = string(item.status)?.toLowerCase()
  if (failed(status)) return "failed"
  const states = asRecord(item.agentsStates) ?? asRecord(item.agents_states)
  const terminal = Object.values(states ?? {}).flatMap((state) => {
    const value = string(asRecord(state)?.status)?.toLowerCase()
    if (!value || !terminalState(value)) return []
    return [failed(value) ? "failed" : "settled"]
  })
  if (terminal.includes("failed")) return "failed"
  if (terminal.includes("settled")) return "settled"
}

function terminalStatus(
  method: "turn/completed" | "turn/aborted",
  params: unknown,
): "failed" | "interrupted" | "succeeded" {
  const status = string(asRecord(asRecord(params)?.turn)?.status)?.toLowerCase()
  if (status === "failed") return "failed"
  if (status === "interrupted" || status === "cancelled" || status === "canceled" || method === "turn/aborted") {
    return "interrupted"
  }
  return "succeeded"
}

function matchesPrimaryThread(params: unknown, expected: string | undefined) {
  if (!expected) return true
  const observed = threadIDFrom(params)
  return observed === undefined || observed === expected
}

function threadIDFrom(params: unknown): string | undefined {
  const record = asRecord(params)
  return string(record?.threadId) ?? string(asRecord(record?.thread)?.id)
}

function turnIDFrom(params: unknown): string | undefined {
  return string(asRecord(asRecord(params)?.turn)?.id)
}

const conversationPrefix = "hconv_codex_"

export function conversationID(threadID: string) {
  return Harness.ConversationID.make(`${conversationPrefix}${encode(threadID)}`)
}

/** Restores a raw thread identifier only inside Core's private launch path. */
export function threadIDFromConversation(conversation: Harness.ConversationInfo): string | undefined {
  if (conversation.provider !== "codex" || !conversation.id.startsWith(conversationPrefix)) return
  const encoded = conversation.id.slice(conversationPrefix.length)
  if (!encoded) return
  try {
    const threadID = decodeURIComponent(encoded)
    return threadID.trim() ? threadID : undefined
  } catch {
    return
  }
}

function workID(runID: Harness.RunID, providerID: string) {
  return Harness.WorkID.make(`hwork_codex_${encode(runID)}_${encode(providerID)}`)
}

function encode(value: string) {
  return encodeURIComponent(value)
}

function terminalState(status: string) {
  return [
    "completed",
    "complete",
    "done",
    "finished",
    "errored",
    "error",
    "failed",
    "notfound",
    "not_found",
    "closed",
    "interrupted",
    "stopped",
    "cancelled",
    "canceled",
  ].includes(status)
}

function failed(status: string | undefined) {
  return (
    status === "errored" ||
    status === "error" ||
    status === "failed" ||
    status === "notfound" ||
    status === "not_found" ||
    status === "interrupted"
  )
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return
  return value as Record<string, unknown>
}

function string(value: unknown): string | undefined {
  if (typeof value !== "string") return
  return value
}
