import { Harness } from "@supercode/schema/harness"
import { NonNegativeInt } from "@supercode/schema/schema"

/** The supported Claude Code stream-JSON contract, not a CLI version range. */
export const protocolVersion = 1 as const

const maxFrameLength = 64 * 1024
const maxInteractionPromptLength = 1024

export interface IDs {
  readonly interaction: (requestID: string) => Harness.InteractionID
  readonly work: (providerWorkID: string) => Harness.WorkID
}

export interface Input {
  /** The caller must opt into the exact stream contract this parser implements. */
  readonly protocolVersion: number
  /** Correlates a provider control with the one server-owned process generation. */
  readonly launchID: Harness.LaunchID
  readonly runID: Harness.RunID
  /** A server-owned session selected for CLI --resume; never sent to clients. */
  readonly expectedSessionID?: string
  readonly ids: IDs
}

export type Fact =
  | { readonly type: "conversation.identified"; readonly providerSessionID: string }
  | { readonly type: "transcript"; readonly transcript: Harness.TranscriptEntry }
  | {
      readonly type: "interaction.requested"
      readonly requestID: string
      readonly interaction: Harness.InteractionRequest
    }
  | {
      readonly type: "interaction.cancelled"
      readonly requestID: string
      readonly interactionID: Harness.InteractionID
    }
  | { readonly type: "work.observed"; readonly providerWorkID: string; readonly work: Harness.WorkItem }
  | {
      readonly type: "work.settled"
      readonly providerWorkID: string
      readonly workID: Harness.WorkID
      readonly status: "settled" | "failed"
    }
  | { readonly type: "run.terminalized"; readonly status: "succeeded" | "failed" | "interrupted" }

/**
 * Provider-local correlations that the owned launch bridge uses to route a
 * later response. They deliberately carry no tool input or credentials.
 */
export type Control =
  | {
      readonly type: "interaction"
      readonly launchID: Harness.LaunchID
      readonly requestID: string
      readonly interactionID: Harness.InteractionID
    }
  | { readonly type: "acknowledge"; readonly launchID: Harness.LaunchID; readonly requestID: string }

/** A bounded diagnostic; raw provider frames never leave this parser. */
export type Issue =
  | { readonly kind: "malformed-frame"; readonly message: "Claude stream frame was not valid JSON." }
  | { readonly kind: "oversized-frame"; readonly message: "Claude stream frame exceeded the size limit." }
  | { readonly kind: "conversation-mismatch"; readonly message: "Claude resumed a different conversation." }

export interface Result {
  readonly facts: readonly Fact[]
  readonly controls: readonly Control[]
  readonly issues: readonly Issue[]
}

export interface Parser {
  push(chunk: string): Result
  finish(): Result
}

/**
 * Creates a pure stream parser for one admitted launch generation. It has no
 * process, storage, or session ownership: the caller persists the returned
 * facts and routes controls only while that generation remains current.
 */
export function create(input: Input): Parser {
  if (input.protocolVersion !== protocolVersion) {
    throw new Error("Unsupported Claude stream protocol version.")
  }
  return new StreamParser(input)
}

class StreamParser implements Parser {
  private buffer = ""
  private discardingOversizedFrame = false
  private ordinal = 0
  private output = ""
  private reasoning = ""
  private terminalized = false
  private providerSessionID: string | undefined
  private readonly interactions = new Map<string, InteractionState>()
  private readonly work = new Map<string, WorkState>()
  private readonly toolUses = new Set<string>()

  constructor(private readonly input: Input) {}

  push(chunk: string): Result {
    const result = emptyResult()
    let remaining = chunk

    while (remaining) {
      if (this.discardingOversizedFrame) {
        const newline = remaining.indexOf("\n")
        if (newline < 0) return result
        this.discardingOversizedFrame = false
        remaining = remaining.slice(newline + 1)
        continue
      }

      const newline = remaining.indexOf("\n")
      if (newline < 0) {
        if (this.buffer.length + remaining.length <= maxFrameLength) {
          this.buffer += remaining
          return result
        }
        this.buffer = ""
        this.discardingOversizedFrame = true
        result.issues.push(oversizedFrame())
        return result
      }

      const line = this.buffer + remaining.slice(0, newline)
      this.buffer = ""
      remaining = remaining.slice(newline + 1)
      if (line.length > maxFrameLength) {
        result.issues.push(oversizedFrame())
        continue
      }
      this.line(stripCarriageReturn(line), result)
    }

    return result
  }

  finish(): Result {
    const result = emptyResult()
    if (this.discardingOversizedFrame) {
      this.discardingOversizedFrame = false
      return result
    }
    const line = this.buffer
    this.buffer = ""
    if (line) this.line(stripCarriageReturn(line), result)
    return result
  }

  private line(line: string, result: MutableResult) {
    if (!line.trim()) return
    const record = parseRecord(line)
    if (!record) {
      result.issues.push(malformedFrame())
      return
    }
    this.record(record, result)
  }

  private record(record: Record<string, unknown>, result: MutableResult) {
    this.conversation(record, result)
    const type = text(record, "type")
    if (type === "control_request" || type === "sdk_control_request") {
      this.controlRequest(record, result)
      return
    }
    if (type === "control_cancel_request") {
      this.controlCancelled(record, result)
      return
    }
    if (type === "stream_event") {
      this.streamEvent(record, result)
      return
    }
    if (type === "assistant") {
      this.assistant(record, result)
      return
    }
    if (type === "system") {
      this.system(record, result)
      return
    }
    if (type === "result") {
      this.result(record, result)
    }
  }

  private conversation(record: Record<string, unknown>, result: MutableResult) {
    const providerSessionID = sessionID(record)
    if (!providerSessionID || providerSessionID === this.providerSessionID) return
    if (this.input.expectedSessionID !== undefined && providerSessionID !== this.input.expectedSessionID) {
      result.issues.push(conversationMismatch())
      return
    }
    this.providerSessionID = providerSessionID
    result.facts.push({ type: "conversation.identified", providerSessionID })
  }

  private controlRequest(record: Record<string, unknown>, result: MutableResult) {
    const request = asRecord(record.request)
    const requestID = text(record, "request_id") ?? text(request, "request_id")
    const subtype = text(request, "subtype") ?? text(record, "subtype")
    if (!requestID || !subtype) {
      result.issues.push(malformedFrame())
      return
    }
    const existing = this.interactions.get(requestID)
    if (existing) {
      if (existing.status === "pending") {
        result.controls.push({
          type: "interaction",
          launchID: this.input.launchID,
          requestID,
          interactionID: existing.interaction.id,
        })
      }
      return
    }

    if (subtype !== "can_use_tool" && subtype !== "permission") {
      result.controls.push({ type: "acknowledge", launchID: this.input.launchID, requestID })
      return
    }

    const toolName = text(request, "tool_name") ?? text(record, "tool_name")
    const toolInput = asRecord(request?.input) ?? asRecord(request?.tool_input) ?? asRecord(record.input) ?? {}
    const kind = interactionKind(toolName)
    const interaction: Harness.InteractionRequest = {
      id: this.input.ids.interaction(requestID),
      runID: this.input.runID,
      kind,
      prompt: interactionPrompt(kind, toolName, toolInput),
    }
    this.interactions.set(requestID, { interaction, status: "pending" })
    result.facts.push({ type: "interaction.requested", requestID, interaction })
    result.controls.push({
      type: "interaction",
      launchID: this.input.launchID,
      requestID,
      interactionID: interaction.id,
    })
  }

  private controlCancelled(record: Record<string, unknown>, result: MutableResult) {
    const requestID = text(record, "request_id") ?? text(asRecord(record.request), "request_id")
    if (!requestID) return
    const state = this.interactions.get(requestID)
    if (!state || state.status === "cancelled") return
    state.status = "cancelled"
    result.facts.push({ type: "interaction.cancelled", requestID, interactionID: state.interaction.id })
  }

  private streamEvent(record: Record<string, unknown>, result: MutableResult) {
    if (isSubagent(record)) return
    const event = asRecord(record.event)
    if (!event) return

    if (text(event, "type") === "content_block_delta") {
      const delta = asRecord(event.delta)
      if (!delta) return
      if (text(delta, "type") === "text_delta") {
        this.delta("output", valueText(delta.text), result)
        return
      }
      if (text(delta, "type") === "thinking_delta") {
        this.delta("reasoning", valueText(delta.thinking), result)
        return
      }
      return
    }

    if (text(event, "type") !== "content_block_start") return
    this.toolUse(event.content_block, result)
  }

  private assistant(record: Record<string, unknown>, result: MutableResult) {
    if (isSubagent(record)) return
    const content = asRecord(record.message)?.content
    if (!Array.isArray(content)) return

    const output = content
      .flatMap((item) => {
        const block = asRecord(item)
        return text(block, "type") === "text" ? [valueText(block?.text)] : []
      })
      .join("")
    const reasoning = content
      .flatMap((item) => {
        const block = asRecord(item)
        return text(block, "type") === "thinking" ? [valueText(block?.thinking)] : []
      })
      .join("")

    const remainingOutput = snapshotRemainder(this.output, output)
    const remainingReasoning = snapshotRemainder(this.reasoning, reasoning)
    this.transcript("output", remainingOutput, result)
    this.transcript("reasoning", remainingReasoning, result)
    this.output = ""
    this.reasoning = ""

    for (const item of content) this.toolUse(item, result)
  }

  private toolUse(item: unknown, result: MutableResult) {
    const block = asRecord(item)
    if (!block || !isToolBlock(block)) return
    const id = text(block, "id")
    const name = text(block, "name")
    if (!id || !name || this.toolUses.has(id)) return
    this.toolUses.add(id)
    this.transcript("tool", `Claude started ${name}.`, result)
  }

  private system(record: Record<string, unknown>, result: MutableResult) {
    const subtype = text(record, "subtype")
    if (subtype === "task_started") {
      const taskID = text(record, "task_id")
      if (taskID && record.ambient !== true) {
        this.observeWork(taskID, text(record, "description") ?? "Claude background work", result)
      }
      return
    }
    if (subtype === "task_updated") {
      const taskID = text(record, "task_id")
      const patch = asRecord(record.patch)
      if (taskID) {
        const description = text(patch, "description")
        if (description) this.observeWork(taskID, description, result)
        const status = workStatus(text(patch, "status"))
        if (status) this.settleWork(taskID, status, result)
      }
      return
    }
    if (subtype === "task_notification") {
      const taskID = text(record, "task_id")
      if (taskID && record.ambient !== true) {
        const status = workStatus(text(record, "status"))
        if (status) this.settleWork(taskID, status, result)
      }
      return
    }
    if (subtype === "background_tasks_changed") {
      this.backgroundTasks(record, result)
      return
    }
    const status = statusText(record)
    if (status) this.transcript("status", status, result)
  }

  private backgroundTasks(record: Record<string, unknown>, result: MutableResult) {
    if (!Array.isArray(record.tasks)) return
    const tasks = record.tasks
    const active = new Set<string>()
    for (const item of tasks) {
      const task = asRecord(item)
      const taskID = text(task, "task_id")
      if (!taskID || task?.ambient === true) continue
      active.add(taskID)
      this.observeWork(taskID, text(task, "description") ?? "Claude background work", result)
    }
    for (const [taskID, work] of this.work) {
      if (work.status === "running" && !active.has(taskID)) {
        this.settleWork(taskID, "settled", result)
      }
    }
  }

  private result(record: Record<string, unknown>, result: MutableResult) {
    if (this.terminalized || isSubagent(record) || replayedTaskNotification(record)) return
    this.terminalized = true
    result.facts.push({ type: "run.terminalized", status: terminalStatus(record) })
  }

  private delta(kind: "output" | "reasoning", value: string, result: MutableResult) {
    if (!value) return
    const current = kind === "output" ? this.output : this.reasoning
    const next = joinedText(current, value)
    const appended = next.slice(current.length)
    if (kind === "output") {
      this.output = next
      this.transcript(kind, appended, result)
      return
    }
    this.reasoning = next
    this.transcript(kind, appended, result)
  }

  private transcript(kind: Harness.TranscriptEntry["kind"], text: string, result: MutableResult) {
    if (!text) return
    result.facts.push({
      type: "transcript",
      transcript: {
        runID: this.input.runID,
        ordinal: NonNegativeInt.make(this.ordinal),
        kind,
        text,
      },
    })
    this.ordinal += 1
  }

  private observeWork(providerWorkID: string, title: string, result: MutableResult) {
    const current = this.work.get(providerWorkID)
    if (current && current.status === "running" && current.title === title) return
    const work: WorkState = current ?? {
      id: this.input.ids.work(providerWorkID),
      title,
      status: "running",
    }
    work.title = title
    work.status = "running"
    this.work.set(providerWorkID, work)
    result.facts.push({
      type: "work.observed",
      providerWorkID,
      work: { id: work.id, runID: this.input.runID, title: work.title, status: "running" },
    })
  }

  private settleWork(providerWorkID: string, status: "settled" | "failed", result: MutableResult) {
    const current = this.work.get(providerWorkID)
    if (current?.status === status) return
    if (!current) this.observeWork(providerWorkID, "Claude background work", result)
    const work = this.work.get(providerWorkID)
    if (!work || work.status !== "running") return
    work.status = status
    result.facts.push({ type: "work.settled", providerWorkID, workID: work.id, status })
  }
}

interface MutableResult {
  facts: Fact[]
  controls: Control[]
  issues: Issue[]
}

interface InteractionState {
  readonly interaction: Harness.InteractionRequest
  status: "pending" | "cancelled"
}

interface WorkState {
  readonly id: Harness.WorkID
  title: string
  status: "running" | "settled" | "failed"
}

function emptyResult(): MutableResult {
  return { facts: [], controls: [], issues: [] }
}

function malformedFrame(): Issue {
  return { kind: "malformed-frame", message: "Claude stream frame was not valid JSON." }
}

function oversizedFrame(): Issue {
  return { kind: "oversized-frame", message: "Claude stream frame exceeded the size limit." }
}

function conversationMismatch(): Issue {
  return { kind: "conversation-mismatch", message: "Claude resumed a different conversation." }
}

function parseRecord(line: string): Record<string, unknown> | undefined {
  try {
    return asRecord(JSON.parse(line))
  } catch {
    return undefined
  }
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return
  return value as Record<string, unknown>
}

function text(record: Record<string, unknown> | undefined, key: string): string | undefined {
  const value = record?.[key]
  return typeof value === "string" && value.trim() ? value : undefined
}

function valueText(value: unknown): string {
  return typeof value === "string" ? value : ""
}

function stripCarriageReturn(line: string): string {
  return line.endsWith("\r") ? line.slice(0, -1) : line
}

function isSubagent(record: Record<string, unknown>): boolean {
  return !!text(record, "parent_tool_use_id")
}

function sessionID(record: Record<string, unknown>): string | undefined {
  if (isSubagent(record)) return
  if (text(record, "type") === "system" && text(record, "subtype")?.startsWith("hook_")) return
  return text(record, "session_id")
}

function isToolBlock(block: Record<string, unknown>): boolean {
  const type = text(block, "type")
  return type === "tool_use" || type === "server_tool_use" || type === "mcp_tool_use"
}

function interactionKind(toolName: string | undefined): Harness.InteractionRequest["kind"] {
  if (toolName === "AskUserQuestion") return "question"
  if (toolName === "ExitPlanMode") return "approval"
  return "permission"
}

function interactionPrompt(
  kind: Harness.InteractionRequest["kind"],
  toolName: string | undefined,
  input: Record<string, unknown>,
): string {
  if (kind === "question") {
    const questions = Array.isArray(input.questions) ? input.questions : []
    const prompt = questions
      .flatMap((item) => {
        const question = asRecord(item)
        return text(question, "question") ?? text(question, "prompt") ?? text(question, "header") ?? []
      })
      .join("\n")
    return prompt ? truncate(`Claude asks: ${prompt}`) : "Claude asks a question."
  }
  if (kind === "approval") return "Claude requests approval for its plan."
  return `Claude requests permission to use ${toolName ?? "a tool"}.`
}

function truncate(value: string): string {
  return value.length <= maxInteractionPromptLength ? value : `${value.slice(0, maxInteractionPromptLength - 1)}…`
}

function workStatus(value: string | undefined): "settled" | "failed" | undefined {
  const status = value?.toLowerCase()
  if (status === "completed") return "settled"
  if (status === "failed" || status === "killed" || status === "stopped") return "failed"
  return undefined
}

function replayedTaskNotification(record: Record<string, unknown>): boolean {
  return text(asRecord(record.origin), "kind") === "task-notification" && record.num_turns === 0
}

function terminalStatus(record: Record<string, unknown>): "succeeded" | "failed" | "interrupted" {
  if (text(record, "subtype") === "success") return "succeeded"
  const terminal = text(record, "terminal_reason")
  const errors = Array.isArray(record.errors)
    ? record.errors.filter((value): value is string => typeof value === "string")
    : []
  if (
    terminal === "aborted_tools" ||
    terminal === "aborted_streaming" ||
    errors.some((value) => /interrupt|cancel/i.test(value))
  ) {
    return "interrupted"
  }
  return "failed"
}

function statusText(record: Record<string, unknown>): string | undefined {
  const subtype = text(record, "subtype") ?? ""
  const compact = subtype.startsWith("compact")
  if (subtype !== "status" && !compact) return
  const value = text(record, "message")?.trim()
  if (value && !lifecycleStatus.has(value.toLowerCase().replace(/[\s.…]+$/, ""))) return value
  return compact ? "Compacted context" : undefined
}

const lifecycleStatus = new Set([
  "requesting",
  "request",
  "responding",
  "response",
  "streaming",
  "thinking",
  "working",
  "running",
  "pending",
  "queued",
  "waiting",
  "in_progress",
  "tool_use",
  "idle",
  "done",
  "completed",
  "status",
  "compact",
])

function joinedText(existing: string, incoming: string): string {
  if (!existing) return incoming
  if (incoming === existing) return incoming.length <= 1 ? existing + incoming : existing
  if (incoming.length > existing.length && incoming.startsWith(existing)) return incoming
  if (
    existing.length > incoming.length &&
    existing.startsWith(incoming) &&
    existing.slice(incoming.length).trim() === ""
  ) {
    return existing
  }
  return existing + incoming
}

function snapshotRemainder(already: string, snapshot: string): string {
  if (!snapshot || !already || snapshot === already || already.startsWith(snapshot)) {
    return !already ? snapshot : ""
  }
  if (snapshot.startsWith(already)) return snapshot.slice(already.length)
  return snapshot
}

const conversationPrefix = "hconv_claude_"

export function conversationID(providerSessionID: string) {
  return Harness.ConversationID.make(`${conversationPrefix}${encodeURIComponent(providerSessionID)}`)
}

/** Restores a raw Claude session identifier only inside Core's private launch path. */
export function sessionIDFromConversation(conversation: Harness.ConversationInfo): string | undefined {
  if (conversation.provider !== "claude" || !conversation.id.startsWith(conversationPrefix)) return
  const encoded = conversation.id.slice(conversationPrefix.length)
  if (!encoded) return
  try {
    const providerSessionID = decodeURIComponent(encoded)
    return providerSessionID.trim() ? providerSessionID : undefined
  } catch {
    return
  }
}
