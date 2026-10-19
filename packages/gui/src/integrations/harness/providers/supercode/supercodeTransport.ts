import { Supercode } from "@supercode/client"
import type {
  ConfigUpdateSafeSettingsInput,
  ConfigSettingsSummary,
  McpServer,
  SessionInfo,
  SessionMessageInfo,
  WorkflowDefinition,
  WorkflowDetail,
  WorkflowRun1,
} from "@supercode/client"
import type { HarnessEvent } from "../../core/types"
import {
  resolveSupercodeEndpoint,
  sameSupercodeEndpoint,
  supercodeAuthorization,
  type SupercodeEndpoint,
} from "./supercodeEndpoint"

export type SupercodeConnectionStatus = "disconnected" | "connecting" | "connected" | "unavailable"
export const SUPERCODE_CONNECTION_CHANGE_EVENT = "supercode:server-connection-change"

function notifyConnectionChange() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(SUPERCODE_CONNECTION_CHANGE_EVENT))
}

export type SupercodeCatalog = {
  providers: { id: string; name: string; models: string[] }[]
  models: { id: string; name: string; providerID: string; variants: string[]; contextWindow?: number }[]
  defaultModel?: { id: string; providerID: string; variant?: string }
}

export type SupercodeSkill = { id: string; name: string; description: string; path: string }

/** The same execution location is used by catalog, skills, MCP and safe settings reads. */
export function supercodeLocation(directory?: string) {
  return directory ? { location: { directory } } : {}
}

export type SupercodeWorkflowAction = "pause" | "resume" | "retry" | "cancel"

export type SupercodePermission = {
  id: string
  sessionID: string
  action: string
  resources: string[]
  message?: string
}

/**
 * The transport is deliberately injectable: the desktop client talks to the
 * server over HTTP, and tests drive the same adapter against a stub instead of
 * mocking a live server (AGENTS.md: no globalThis mocks).
 */
export type SupercodeTransport = {
  status(): SupercodeConnectionStatus
  /** Resolves the current endpoint, connecting when one is available. */
  connect(): Promise<SupercodeConnectionStatus>
  disconnect(): Promise<void>
  catalog(directory?: string): Promise<SupercodeCatalog>
  skills(directory?: string): Promise<SupercodeSkill[]>
  mcp(directory?: string): Promise<McpServer[]>
  settings(directory?: string): Promise<ConfigSettingsSummary>
  updateSettings(patch: ConfigUpdateSafeSettingsInput): Promise<void>
  sessionTranscript(sessionID: string): Promise<{ session: SessionInfo; messages: SessionMessageInfo[] }>
  sessionModel(sessionID: string): Promise<{ id: string; providerID: string; variant?: string } | undefined>
  switchModel(input: { sessionID: string; model: { id: string; providerID: string; variant?: string } }): Promise<void>
  sessionUltracode(sessionID: string): Promise<boolean>
  setSessionUltracode(sessionID: string, on: boolean): Promise<void>
  workflowDefinitions(sessionID: string): Promise<WorkflowDefinition[]>
  workflowRuns(sessionID: string): Promise<WorkflowRun1[]>
  recentWorkflowRuns(sessionID?: string, limit?: number): Promise<WorkflowRun1[]>
  workflowDetail(runID: string): Promise<WorkflowDetail>
  startWorkflow(input: {
    sessionID: string
    workflow: string
    input?: string
    script?: string
    path?: string
  }): Promise<WorkflowRun1>
  controlWorkflow(runID: string, action: SupercodeWorkflowAction): Promise<WorkflowRun1>
  saveWorkflow(input: { runID: string; name?: string; scope?: "project" | "global" }): Promise<WorkflowDefinition>
  createSession(input: {
    title?: string
    directory: string
    model?: { id: string; providerID: string; variant?: string }
  }): Promise<{ id: string }>
  prompt(input: { sessionID: string; text: string; id?: string; skills?: readonly string[] }): Promise<void>
  interrupt(sessionID: string): Promise<void>
  permissions(sessionID: string): Promise<SupercodePermission[]>
  reply(input: { sessionID: string; requestID: string; decision: "once" | "always" | "reject" }): Promise<void>
  /** Durable, replayable activity for one session. `onSettled` fires when a turn ends. */
  follow(
    sessionID: string,
    signal: AbortSignal,
    onEvent: (event: HarnessEvent) => void,
    onSettled?: () => void,
    onReady?: () => void,
  ): Promise<void>
}

export function createSupercodeTransport(options?: {
  resolveEndpoint?: () => Promise<SupercodeEndpoint | null>
  headers?: (endpoint: SupercodeEndpoint) => Record<string, string>
}): SupercodeTransport {
  let endpoint: SupercodeEndpoint | null = null
  let client: ReturnType<typeof Supercode.make> | null = null
  let status: SupercodeConnectionStatus = "disconnected"
  let connecting: Promise<SupercodeConnectionStatus> | null = null
  const followers = new Set<AbortController>()

  const ensureClient = async () => {
    const resolved =
      options?.resolveEndpoint !== undefined
        ? await options.resolveEndpoint()
        : (await resolveSupercodeEndpoint()).endpoint
    if (!resolved) {
      const hadEndpoint = endpoint !== null
      status = "unavailable"
      client = null
      endpoint = null
      if (hadEndpoint) notifyConnectionChange()
      return null
    }
    if (client && sameSupercodeEndpoint(endpoint, resolved)) return client
    const changedEndpoint = endpoint !== null
    endpoint = resolved
    client = Supercode.make({
      baseUrl: resolved.url,
      headers: (options?.headers ?? supercodeAuthorization)(resolved),
    })
    if (changedEndpoint) notifyConnectionChange()
    return client
  }

  return {
    status: () => status,
    connect() {
      if (connecting) return connecting
      const pending = (async (): Promise<SupercodeConnectionStatus> => {
        const previous = status
        status = "connecting"
        try {
          const ensured = await ensureClient()
          if (!ensured) return "unavailable"
          await ensured.server.info()
          status = "connected"
          if (previous !== status) notifyConnectionChange()
          return "connected"
        } catch {
          status = "unavailable"
          if (previous !== status) notifyConnectionChange()
          return "unavailable"
        }
      })()
      connecting = pending
      void pending.finally(() => {
        if (connecting === pending) connecting = null
      })
      return pending
    },
    async disconnect() {
      for (const follower of followers) follower.abort()
      followers.clear()
      client = null
      endpoint = null
      status = "disconnected"
      notifyConnectionChange()
    },
    async catalog(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const input = supercodeLocation(directory)
      const result = (await ensured.model.safeCatalog(input)).data
      return {
        providers: result.providers.map((provider) => ({
          ...provider,
          models: result.models.filter((model) => model.providerID === provider.id).map((model) => model.id),
        })),
        models: result.models,
        ...(result.defaultModel ? { defaultModel: result.defaultModel } : {}),
      }
    },
    async settings(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.config.safeSettings(supercodeLocation(directory))
    },
    async skills(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.skill.list(supercodeLocation(directory))).data.map((skill) => ({
        id: skill.id,
        name: skill.name,
        description: skill.description ?? "",
        path: skill.path,
      }))
    },
    async mcp(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      // MCP startup/auth failures may contain response bodies or resolved config.
      // Keep only status metadata in browser state; never pass raw errors to views.
      return (await ensured.mcp.list(supercodeLocation(directory))).data.map((server) => ({
        ...server,
        status:
          server.status.status === "failed" || server.status.status === "needs_auth"
            ? { status: server.status.status, error: "See the server CLI for details" }
            : server.status.status === "pending"
              ? { status: "pending" as const, ...(server.status.attempt ? { attempt: server.status.attempt } : {}) }
              : server.status,
      }))
    },
    async updateSettings(patch) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.config.updateSafeSettings(patch)
    },
    async sessionTranscript(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.get({ sessionID })
      // Private request context must never be fetched through general System,
      // skill or reasoning messages, even if the caller later filters them.
      const pages = await Promise.all(
        (["user", "assistant"] as const).map(async (type) => {
          const messages: SessionMessageInfo[] = []
          let cursor: string | undefined
          do {
            const page = await ensured.message.list({
              sessionID,
              type,
              limit: 200,
              ...(cursor ? { cursor } : { order: "asc" }),
            })
            messages.push(...page.data)
            cursor = page.cursor.next ?? undefined
          } while (cursor)
          return messages
        }),
      )
      const messages = pages.flat().sort((a, b) => a.time.created - b.time.created || a.id.localeCompare(b.id))
      return { session, messages }
    },
    async sessionModel(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.get({ sessionID })).model
    },
    async switchModel(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.switchModel(input)
    },
    async sessionUltracode(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.get({ sessionID })).metadata?.ultracode === true
    },
    async setSessionUltracode(sessionID, on) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.get({ sessionID })
      await ensured.session.update({ sessionID, metadata: { ...session.metadata, ultracode: on } })
    },
    async workflowDefinitions(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.definition.list({ sessionID })
    },
    async workflowRuns(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.list({ sessionID })
    },
    async recentWorkflowRuns(sessionID, limit) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.recent({ ...(sessionID ? { sessionID } : {}), ...(limit ? { limit } : {}) })
    },
    async workflowDetail(runID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.get({ runID })
    },
    async startWorkflow(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.start(input)
    },
    async controlWorkflow(runID, action) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow[action]({ runID })
    },
    async saveWorkflow(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.save(input)
    },
    async createSession(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.create({
        title: input.title,
        location: { directory: input.directory },
        model: input.model ?? null,
      })
      return { id: session.id }
    },
    async prompt(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      // The generated input is flat: the prompt body fields are hoisted beside
      // `sessionID`, and the model belongs to the session, not the prompt.
      await ensured.session.prompt({
        sessionID: input.sessionID,
        id: input.id ?? null,
        text: input.text,
        ...(input.skills?.length ? { skills: input.skills.map((id) => ({ id })) } : {}),
      })
    },
    async interrupt(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) return
      await ensured.session.interrupt({ sessionID })
    },
    async permissions(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) return []
      const response = await ensured.permission.request.list({})
      return (response.data ?? [])
        .filter((request) => request.sessionID === sessionID)
        .map((request) => ({
          id: request.id,
          sessionID: request.sessionID,
          action: request.action,
          resources: [...(request.resources ?? [])],
          message: request.message,
        }))
    },
    async reply(input) {
      const ensured = await ensureClient()
      if (!ensured) return
      await ensured.permission.reply({
        sessionID: input.sessionID,
        requestID: input.requestID,
        decision: input.decision,
      })
    },
    async follow(sessionID, signal, onEvent, onSettled, onReady) {
      const ensured = await ensureClient()
      if (!ensured) return
      const controller = new AbortController()
      followers.add(controller)
      const abort = () => controller.abort()
      signal.addEventListener("abort", abort, { once: true })
      try {
        // A new follower reads old durable events before its log.synced marker.
        // The transcript already contains those messages; dispatch only events
        // after the marker, and admit our own prompt once the follower is live.
        let ready = false
        for await (const item of ensured.session.log({ sessionID, follow: true }, { signal: controller.signal })) {
          if (controller.signal.aborted) break
          if (item.type === "log.synced") {
            ready = true
            onReady?.()
            continue
          }
          if (!ready) continue
          const event = toHarnessEvent(item)
          if (event) onEvent(event)
          if (isTurnSettled(item)) onSettled?.()
        }
        if (!ready && !controller.signal.aborted) throw new Error("The Supercode session log ended before it was ready")
      } finally {
        signal.removeEventListener("abort", abort)
        followers.delete(controller)
      }
    },
  }
}

/**
 * Durable-log item → harness event. The item is a `SessionEvent.DurableLog`:
 * the type tag and the `data` payload are what the server writes, so the
 * mapping reads exactly those fields (see `packages/schema/src/session-event.ts`).
 */
export function toHarnessEvent(item: unknown): HarnessEvent | null {
  const { type, data } = frame(item)
  if (!type) return null
  if (type === "session.text.delta") {
    const delta = field(data, "delta")
    return delta ? { type: "message.delta", text: delta } : null
  }
  if (type === "session.reasoning.delta") {
    const delta = field(data, "delta")
    return delta ? { type: "reasoning.delta", text: delta } : null
  }
  if (type === "session.execution.interrupted") {
    return { type: "status", text: "Interrupted" }
  }
  if (type === "session.execution.failed") {
    return { type: "session.error", message: structuredError(data) ?? "Session execution failed" }
  }
  return null
}

/** True when the item ends a turn: the adapter keeps `sendTurn` pending until then. */
export function isTurnSettled(item: unknown): boolean {
  const { type } = frame(item)
  if (!type) return false
  return (
    type === "session.execution.succeeded" ||
    type === "session.execution.failed" ||
    type === "session.execution.interrupted"
  )
}

function frame(item: unknown): { type: string | null; data: unknown } {
  if (typeof item !== "object" || item === null) return { type: null, data: undefined }
  const type = (item as { type?: unknown }).type
  return { type: typeof type === "string" ? type : null, data: (item as { data?: unknown }).data }
}

function field(data: unknown, key: string): string | null {
  if (typeof data !== "object" || data === null) return null
  const value = (data as Record<string, unknown>)[key]
  return typeof value === "string" && value.length > 0 ? value : null
}

function structuredError(data: unknown): string | null {
  if (typeof data !== "object" || data === null) return null
  const error = (data as { error?: unknown }).error
  if (typeof error === "string") return error
  if (typeof error === "object" && error !== null) {
    const message = (error as { message?: unknown }).message
    if (typeof message === "string") return message
  }
  return null
}
