import { Supercode } from "@supercode/client"
import type {
  HarnessCapabilityOutput,
  HarnessConfigOutput,
  HarnessDetailOutput,
  HarnessInteractionRespondOutput,
  HarnessInterruptOutput,
  HarnessLogOutput,
  HarnessProvider,
  HarnessRecoverOutput,
  HarnessRunOutput,
  HarnessSnapshotOutput,
  HarnessSteerOutput,
  SessionInfo,
} from "@supercode/client"
import type { HarnessEvent } from "../../core/types"
import {
  resolveSupercodeEndpoint,
  sameSupercodeEndpoint,
  supercodeAuthorization,
  type SupercodeEndpoint,
} from "./supercodeEndpoint"

export type SupercodeConnectionStatus = "disconnected" | "connecting" | "connected" | "unavailable"

export type SupercodeCatalog = {
  providers: { id: string; name: string; models: string[] }[]
  models: { id: string; name: string; providerID: string }[]
}

export type SupercodePermission = {
  id: string
  sessionID: string
  action: string
  resources: string[]
  message?: string
}

/** The configured external harnesses the server may own. */
export type SupercodeHarnessProvider = HarnessProvider
export type SupercodeHarnessCapability = HarnessCapabilityOutput[number]
export type SupercodeHarnessConfig = HarnessConfigOutput
export type SupercodeHarnessDetail = HarnessDetailOutput
export type SupercodeHarnessSnapshot = HarnessSnapshotOutput
export type SupercodeHarnessLogEntry = HarnessLogOutput[number]
export type SupercodeHarnessRun = HarnessRunOutput
export type SupercodeHarnessSteer = HarnessSteerOutput
export type SupercodeHarnessInterrupt = HarnessInterruptOutput
export type SupercodeHarnessInteraction = HarnessInteractionRespondOutput
export type SupercodeHarnessRecovery = HarnessRecoverOutput

/**
 * A harness session found through the ordinary server session listing, then
 * hydrated through the harness boundary. The GUI never infers this from a
 * provider token or a local process.
 */
export type SupercodeHarnessSession = {
  id: string
  provider: SupercodeHarnessProvider
  directory: string
  title?: string
  model?: SessionInfo["model"]
  detail: SupercodeHarnessDetail
}

/**
 * A fulfilled discovery is authoritative about which server harness sessions
 * still exist. Details can lag or fail independently, so their ids are kept
 * even when they are not yet available to hydrate into GUI sessions.
 */
export type SupercodeHarnessDiscovery = {
  sessions: SupercodeHarnessSession[]
  sessionIDs: string[]
}

export type SupercodeHarnessListInput = {
  directory?: string
  /** Per-page server list size; discovery follows the server cursor. */
  limit?: number
}

/**
 * A server-normalized interaction keeps its durable string identity until the
 * adapter maps it to the GUI's legacy numeric approval callback.
 */
export type SupercodeHarnessEvent =
  | HarnessEvent
  | {
      type: "harness.interaction.requested"
      interactionID: string
      kind: "permission" | "question" | "approval"
      prompt: string
    }
  | {
      type: "harness.interaction.resolved"
      interactionID: string
      decision: "allow" | "deny" | "cancelled"
    }

export type SupercodeHarnessFollowInput = {
  sessionID: string
  signal: AbortSignal
  /** The snapshot and its watermark are read atomically before replay begins. */
  onSnapshot?: (snapshot: SupercodeHarnessSnapshot) => void
  onEvent: (entry: SupercodeHarnessLogEntry) => void
  /** A log or replacement-snapshot read failed; the transport will retry it. */
  onReconciliationError?: () => void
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
  createSession(input: {
    title?: string
    directory: string
    model?: { id: string; providerID: string }
  }): Promise<{ id: string }>
  /** Permanently remove a server session through the generic session API. */
  deleteSession(sessionID: string): Promise<void>
  prompt(input: { sessionID: string; text: string; id?: string }): Promise<void>
  interrupt(sessionID: string): Promise<void>
  permissions(sessionID: string): Promise<SupercodePermission[]>
  reply(input: { sessionID: string; requestID: string; decision: "once" | "always" | "reject" }): Promise<void>
  /** Durable, replayable activity for one session. `onSettled` fires when a turn ends. */
  follow(
    sessionID: string,
    signal: AbortSignal,
    onEvent: (event: HarnessEvent) => void,
    onSettled?: () => void,
  ): Promise<void>
  /** Server-owned Codex/Claude capability matrix for one selected directory. No launch settings cross this boundary. */
  harnessCapabilities(directory?: string): Promise<SupercodeHarnessCapability[]>
  /** Redacted public harness configuration for one selected directory only. */
  harnessConfig(directory?: string): Promise<SupercodeHarnessConfig>
  /**
   * Discovers only server-owned Codex/Claude sessions via the public session
   * list, then reads their public harness projections. Local legacy sessions
   * are deliberately absent from this path.
   */
  /** A failed or unavailable server rejects; a fulfilled empty result is authoritative. */
  listHarnessSessions(input?: SupercodeHarnessListInput): Promise<SupercodeHarnessDiscovery>
  createHarnessSession(input: {
    provider: SupercodeHarnessProvider
    title?: string
    directory?: string
  }): Promise<SupercodeHarnessDetail>
  harnessDetail(sessionID: string): Promise<SupercodeHarnessDetail>
  harnessSnapshot(sessionID: string): Promise<SupercodeHarnessSnapshot>
  harnessLog(input: { sessionID: string; after?: number; limit?: number }): Promise<SupercodeHarnessLogEntry[]>
  runHarness(input: { sessionID: string; text: string; id?: string }): Promise<SupercodeHarnessRun>
  steerHarness(input: { sessionID: string; text: string; id?: string }): Promise<SupercodeHarnessSteer>
  interruptHarness(sessionID: string): Promise<SupercodeHarnessInterrupt>
  respondHarnessInteraction(input: {
    sessionID: string
    interactionID: string
    outcome: "accepted" | "declined"
    answer?: string
  }): Promise<SupercodeHarnessInteraction>
  recoverHarnessSession(sessionID: string): Promise<SupercodeHarnessRecovery>
  /** Reconciles a harness snapshot with its durable log, then polls for later facts. */
  followHarness(input: SupercodeHarnessFollowInput): Promise<void>
}

type SupercodeClient = ReturnType<typeof Supercode.make>

export type SupercodeTransportOptions = {
  resolveEndpoint?: () => Promise<SupercodeEndpoint | null>
  headers?: (endpoint: SupercodeEndpoint) => Record<string, string>
  /** Test seam; production always constructs the generated client below. */
  makeClient?: (endpoint: SupercodeEndpoint, headers: Record<string, string>) => SupercodeClient
  /** Polling is a live-update optimization; snapshot + log remains authoritative. */
  pollIntervalMs?: number
}

export function createSupercodeTransport(options?: SupercodeTransportOptions): SupercodeTransport {
  let endpoint: SupercodeEndpoint | null = null
  let client: SupercodeClient | null = null
  let status: SupercodeConnectionStatus = "disconnected"
  const followers = new Set<AbortController>()
  const harnessDetailCache = new Map<string, SupercodeHarnessDetail>()
  const pollIntervalMs = Math.max(0, options?.pollIntervalMs ?? 250)

  const ensureClient = async () => {
    const resolved =
      options?.resolveEndpoint !== undefined
        ? await options.resolveEndpoint()
        : (await resolveSupercodeEndpoint()).endpoint
    if (!resolved) {
      status = "unavailable"
      client = null
      endpoint = null
      harnessDetailCache.clear()
      return null
    }
    if (client && sameSupercodeEndpoint(endpoint, resolved)) return client
    harnessDetailCache.clear()
    endpoint = resolved
    const headers = (options?.headers ?? supercodeAuthorization)(resolved)
    const makeClient =
      options?.makeClient ??
      ((server: SupercodeEndpoint, values: Record<string, string>) =>
        Supercode.make({ baseUrl: server.url, headers: values }))
    client = makeClient(resolved, headers)
    return client
  }

  const requiredClient = async () => {
    const ensured = await ensureClient()
    if (!ensured) throw new Error("No Supercode server is connected")
    return ensured
  }

  const discoveredHarnessDetail = async (ensured: SupercodeClient, sessionID: string) => {
    const cached = harnessDetailCache.get(sessionID)
    if (cached?.snapshot.cursor) {
      try {
        const changes = await ensured.harness.log({ sessionID, after: cached.snapshot.cursor.watermark, limit: 1 })
        if (changes.length === 0) return cached
      } catch {
        // An expired or unavailable replay cursor falls back to an atomic detail read.
      }
    }
    const detail = await ensured.harness.detail({ sessionID })
    harnessDetailCache.set(sessionID, detail)
    return detail
  }

  return {
    status: () => status,
    async connect() {
      status = "connecting"
      try {
        const ensured = await ensureClient()
        if (!ensured) return status
        await ensured.server.info()
        status = "connected"
        return status
      } catch {
        status = "unavailable"
        return status
      }
    },
    async disconnect() {
      for (const follower of followers) follower.abort()
      followers.clear()
      client = null
      endpoint = null
      harnessDetailCache.clear()
      status = "disconnected"
    },
    async catalog(directory) {
      const ensured = await requiredClient()
      const input = directory ? { location: { directory } } : undefined
      const [providers, models] = await Promise.all([ensured.provider.list(input), ensured.model.list(input)])
      const modelList = models.data ?? []
      return {
        providers: (providers.data ?? []).map((provider) => ({
          id: provider.id,
          name: provider.name ?? provider.id,
          models: modelList.filter((model) => model.providerID === provider.id).map((model) => model.id),
        })),
        models: modelList.map((model) => ({
          id: model.id,
          name: model.name ?? model.modelID,
          providerID: model.providerID,
        })),
      }
    },
    async createSession(input) {
      const ensured = await requiredClient()
      const session = await ensured.session.create({
        title: input.title,
        location: { directory: input.directory },
        model: input.model ?? null,
      })
      return { id: session.id }
    },
    async deleteSession(sessionID) {
      await (await requiredClient()).session.remove({ sessionID })
      harnessDetailCache.delete(sessionID)
    },
    async prompt(input) {
      const ensured = await requiredClient()
      // The generated input is flat: the prompt body fields are hoisted beside
      // `sessionID`, and the model belongs to the session, not the prompt.
      await ensured.session.prompt({ sessionID: input.sessionID, id: input.id ?? null, text: input.text })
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
    async follow(sessionID, signal, onEvent, onSettled) {
      const ensured = await ensureClient()
      if (!ensured) return
      const controller = new AbortController()
      followers.add(controller)
      const abort = () => controller.abort()
      signal.addEventListener("abort", abort, { once: true })
      try {
        for await (const item of ensured.session.log({ sessionID, follow: true })) {
          if (controller.signal.aborted) break
          const event = toHarnessEvent(item)
          if (event) onEvent(event)
          if (isTurnSettled(item)) onSettled?.()
        }
      } finally {
        signal.removeEventListener("abort", abort)
        followers.delete(controller)
      }
    },
    async harnessCapabilities(directory) {
      return (await requiredClient()).harness.capability(
        directory === undefined ? undefined : { location: { directory } },
      )
    },
    async harnessConfig(directory) {
      return (await requiredClient()).harness.config(directory === undefined ? undefined : { location: { directory } })
    },
    async listHarnessSessions(input) {
      const ensured = await requiredClient()
      try {
        await ensured.server.info()
        status = "connected"
      } catch (error) {
        status = "unavailable"
        throw error
      }
      const sessions: SessionInfo[] = []
      const cursors = new Set<string>()
      let cursor: string | undefined
      while (true) {
        const page = await ensured.session.list({
          limit: input?.limit ?? 100,
          order: "desc",
          ...(cursor ? { cursor } : input?.directory ? { directory: input.directory } : {}),
        })
        sessions.push(...page.data)
        const next = page.cursor.next
        if (!next || page.data.length === 0 || cursors.has(next)) break
        cursors.add(next)
        cursor = next
      }
      const harnessSessions = sessions.filter(isServerHarnessSession)
      const retained = new Set(harnessSessions.map((session) => session.id))
      for (const sessionID of harnessDetailCache.keys()) {
        if (!retained.has(sessionID)) harnessDetailCache.delete(sessionID)
      }
      const details = await Promise.allSettled(
        harnessSessions.map(async (session) => ({
          id: session.id,
          provider: session.harness.provider,
          directory: session.location.directory,
          ...(session.title ? { title: session.title } : {}),
          ...(session.model ? { model: session.model } : {}),
          detail: await discoveredHarnessDetail(ensured, session.id),
        })),
      )
      return {
        sessionIDs: harnessSessions.map((session) => session.id),
        sessions: details.flatMap((result) => (result.status === "fulfilled" ? [result.value] : [])),
      }
    },
    async createHarnessSession(input) {
      return (await requiredClient()).harness.create({
        provider: input.provider,
        ...(input.title === undefined ? {} : { title: input.title }),
        ...(input.directory === undefined ? {} : { location: { directory: input.directory } }),
      })
    },
    async harnessDetail(sessionID) {
      return (await requiredClient()).harness.detail({ sessionID })
    },
    async harnessSnapshot(sessionID) {
      return (await requiredClient()).harness.snapshot({ sessionID })
    },
    async harnessLog(input) {
      return (await requiredClient()).harness.log(input)
    },
    async runHarness(input) {
      return (await requiredClient()).harness.run(input)
    },
    async steerHarness(input) {
      return (await requiredClient()).harness.steer(input)
    },
    async interruptHarness(sessionID) {
      return (await requiredClient()).harness.interrupt({ sessionID })
    },
    async respondHarnessInteraction(input) {
      return (await requiredClient()).harness.interaction.respond(input)
    },
    async recoverHarnessSession(sessionID) {
      return (await requiredClient()).harness.recover({ sessionID })
    },
    async followHarness(input) {
      const ensured = await requiredClient()
      const controller = new AbortController()
      followers.add(controller)
      const abort = () => controller.abort()
      input.signal.addEventListener("abort", abort, { once: true })
      try {
        const retryBaseMs = Math.max(25, pollIntervalMs)
        let retryDelayMs = retryBaseMs
        while (!controller.signal.aborted) {
          try {
            const snapshot = await ensured.harness.snapshot(
              { sessionID: input.sessionID },
              { signal: controller.signal },
            )
            input.onSnapshot?.(snapshot)
            let after = snapshot.cursor?.watermark
            retryDelayMs = retryBaseMs
            while (!controller.signal.aborted) {
              try {
                const log = await ensured.harness.log(
                  { sessionID: input.sessionID, ...(after === undefined ? {} : { after }), limit: 100 },
                  { signal: controller.signal },
                )
                let received = false
                for (const entry of log) {
                  if (after !== undefined && entry.seq <= after) continue
                  after = entry.seq
                  received = true
                  input.onEvent(entry)
                }
                if (!received || log.length < 100) await abortableDelay(pollIntervalMs, controller.signal)
              } catch {
                if (controller.signal.aborted) return
                input.onReconciliationError?.()
                break
              }
            }
          } catch {
            if (controller.signal.aborted) return
            input.onReconciliationError?.()
          }
          if (controller.signal.aborted) return
          await abortableDelay(retryDelayMs, controller.signal)
          retryDelayMs = Math.min(retryDelayMs * 2, 5_000)
        }
      } finally {
        input.signal.removeEventListener("abort", abort)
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
function isServerHarnessSession(
  session: SessionInfo,
): session is SessionInfo & { executionKind: "harness"; harness: { provider: SupercodeHarnessProvider } } {
  return (
    session.executionKind === "harness" &&
    (session.harness?.provider === "claude" || session.harness?.provider === "codex")
  )
}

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

/**
 * Replays the server's normalized facts into the GUI's presentation events.
 * This deliberately has no provider protocol knowledge: the server owns all
 * Codex/Claude translation before the fact reaches this boundary.
 */
export function eventsFromHarnessLog(entry: SupercodeHarnessLogEntry): SupercodeHarnessEvent[] {
  const fact = entry.event
  if (fact.type === "harness.bound") {
    return [{ type: "session.providerBound", providerSessionId: fact.data.sessionID }]
  }
  if (fact.type === "harness.conversation.identified") return []
  if (fact.type === "harness.launch.admitted") return [{ type: "session.started" }]
  if (fact.type === "harness.launch.ended") {
    return [{ type: "session.ended", code: fact.data.exitCode }]
  }
  if (fact.type === "harness.launch.recovery-required") {
    return [{ type: "status", key: fact.data.launchID, text: `Recovery required: ${fact.data.reason}` }]
  }
  if (fact.type === "harness.run.admitted") {
    return [{ type: "turn.started", providerTurnId: fact.data.runID }]
  }
  if (fact.type === "harness.run.dispatch-intended" || fact.type === "harness.run.dispatch-acknowledged") return []
  if (fact.type === "harness.run.dispatch-indeterminate") {
    return [{ type: "session.error", message: fact.data.reason }]
  }
  if (fact.type === "harness.run.terminalized") return terminalEvents(fact.data.status)
  if (fact.type === "harness.transcript.appended") return transcriptEvents(fact.data.transcript)
  if (fact.type === "harness.interaction.requested") {
    return [
      {
        type: "harness.interaction.requested",
        interactionID: fact.data.interaction.id,
        kind: fact.data.interaction.kind,
        prompt: fact.data.interaction.prompt,
      },
    ]
  }
  if (fact.type === "harness.interaction.settled") {
    return [
      {
        type: "harness.interaction.resolved",
        interactionID: fact.data.interactionID,
        // Historical raw-response settlements intentionally have no public
        // outcome. Clear their prompt without inventing a denial.
        decision: fact.data.outcome === "accepted" ? "allow" : fact.data.outcome === "declined" ? "deny" : "cancelled",
      },
    ]
  }
  if (fact.type === "harness.interaction.cancelled") {
    return [{ type: "harness.interaction.resolved", interactionID: fact.data.interactionID, decision: "cancelled" }]
  }
  if (fact.type === "harness.work.observed") {
    return [{ type: "status", key: fact.data.work.id, text: fact.data.work.title }]
  }
  return [{ type: "status", key: fact.data.workID, text: `Work ${fact.data.status}` }]
}

/** Rebuilds the visible state from the atomic server snapshot before live replay. */
export function eventsFromHarnessSnapshot(
  snapshot: SupercodeHarnessSnapshot,
  knownTranscript: ReadonlySet<string> = new Set(),
): SupercodeHarnessEvent[] {
  const events: SupercodeHarnessEvent[] = [{ type: "session.providerBound", providerSessionId: snapshot.sessionID }]
  if (snapshot.freshness === "stale-reconciling") {
    events.push({ type: "status", key: "harness.replay", text: "Harness activity is stale; reconciling." })
  }
  if (snapshot.freshness === "replay-failed") {
    events.push({
      type: "status",
      key: "harness.replay",
      text: "Harness activity replay failed; recovery is required.",
    })
  }
  if (snapshot.launch?.status === "active") events.push({ type: "session.started" })
  if (snapshot.launch?.status === "ended") events.push({ type: "session.ended", code: snapshot.launch.exitCode })
  if (snapshot.recoveryReason) {
    events.push({ type: "status", key: snapshot.launch?.id, text: `Recovery required: ${snapshot.recoveryReason}` })
  }
  if (snapshot.run) events.push({ type: "turn.started", providerTurnId: snapshot.run.id })
  for (const transcript of snapshot.transcript) {
    if (knownTranscript.has(harnessTranscriptKey(transcript))) continue
    events.push(...transcriptEvents(transcript))
  }
  for (const interaction of snapshot.interactions) {
    if (interaction.status === "pending") {
      events.push({
        type: "harness.interaction.requested",
        interactionID: interaction.id,
        kind: interaction.kind,
        prompt: interaction.prompt,
      })
      continue
    }
    if (interaction.status === "cancelled") {
      events.push({ type: "harness.interaction.resolved", interactionID: interaction.id, decision: "cancelled" })
      continue
    }
    events.push({
      type: "harness.interaction.resolved",
      interactionID: interaction.id,
      // A V1 durable row can prove settlement without safely preserving its
      // answer or semantic outcome. Treat it as neutral instead of denial.
      decision:
        interaction.outcome === "accepted" ? "allow" : interaction.outcome === "declined" ? "deny" : "cancelled",
    })
  }
  for (const work of snapshot.work) {
    events.push({ type: "status", key: work.id, text: work.title })
  }
  if (snapshot.run?.status) events.push(...terminalEvents(snapshot.run.status))
  return events
}

function transcriptEvents(transcript: SupercodeHarnessSnapshot["transcript"][number]): HarnessEvent[] {
  if (transcript.kind === "output") return [{ type: "message.delta", text: transcript.text }]
  if (transcript.kind === "reasoning") return [{ type: "reasoning.delta", text: transcript.text }]
  if (transcript.kind === "input") return []
  return [{ type: "status", key: `${transcript.runID}:${transcript.ordinal}`, text: transcript.text }]
}

export function harnessTranscriptKey(transcript: SupercodeHarnessSnapshot["transcript"][number]): string {
  return `${transcript.runID}:${transcript.ordinal}`
}

function terminalEvents(status: "succeeded" | "failed" | "interrupted"): HarnessEvent[] {
  if (status === "succeeded") return [{ type: "message.completed" }]
  if (status === "interrupted") return [{ type: "status", text: "Interrupted" }]
  return [{ type: "session.error", message: "Harness run failed" }]
}

function abortableDelay(milliseconds: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    let timeout: ReturnType<typeof setTimeout> | undefined
    const complete = () => {
      if (timeout !== undefined) clearTimeout(timeout)
      signal.removeEventListener("abort", complete)
      resolve()
    }
    if (signal.aborted || milliseconds === 0) return complete()
    timeout = setTimeout(complete, milliseconds)
    signal.addEventListener("abort", complete, { once: true })
  })
}
