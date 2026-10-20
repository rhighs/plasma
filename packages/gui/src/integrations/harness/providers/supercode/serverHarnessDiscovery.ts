import {
  newServerHarnessSession,
  serverHarnessProvider,
  type Block,
  type Session,
} from "../../../../features/sessions/model/session"
import type { SupercodeHarnessDiscovery, SupercodeHarnessSession, SupercodeTransport } from "./supercodeTransport"
import { serverHarnessPresentationRequestID, serverHarnessQuestionPrompt } from "./serverHarnessInteraction"

export type ServerHarnessReconciliation = {
  /** The GUI sessions after applying the server's authoritative snapshots. */
  sessions: Session[]
  /** Sessions whose server binding should be registered with the bridge. */
  bound: Session[]
  changed: boolean
}

export const SERVER_HARNESS_REFRESH_MS = 5_000

type ServerHarnessRefreshLoopOptions = {
  intervalMs?: number
  isVisible?: () => boolean
  schedule?: (refresh: () => void, intervalMs: number) => () => void
  subscribeVisibility?: (onVisible: () => void) => () => void
}

/**
 * Keeps global discovery current without creating overlapping list/detail
 * requests. A burst of focus, visibility, or interval signals becomes one
 * follow-up pass after the current server read settles.
 */
export function createServerHarnessRefreshLoop(
  refresh: () => Promise<void> | void,
  options?: ServerHarnessRefreshLoopOptions,
) {
  const isVisible = options?.isVisible ?? (() => document.visibilityState === "visible")
  const schedule =
    options?.schedule ??
    ((tick, intervalMs) => {
      const timer = window.setInterval(tick, intervalMs)
      return () => window.clearInterval(timer)
    })
  const subscribeVisibility =
    options?.subscribeVisibility ??
    ((onVisible) => {
      document.addEventListener("visibilitychange", onVisible)
      return () => document.removeEventListener("visibilitychange", onVisible)
    })
  let disposed = false
  let flight: Promise<void> | undefined
  let queued = false

  const run = () => {
    if (disposed || !isVisible()) return
    if (flight) {
      queued = true
      return
    }
    queued = false
    const current = Promise.resolve().then(refresh)
    flight = current
    void current
      .catch(() => undefined)
      .finally(() => {
        if (flight !== current) return
        flight = undefined
        if (!queued || disposed || !isVisible()) return
        queued = false
        run()
      })
  }
  const onVisible = () => {
    if (isVisible()) run()
  }
  const stop = schedule(run, options?.intervalMs ?? SERVER_HARNESS_REFRESH_MS)
  const unsubscribe = subscribeVisibility(onVisible)

  return {
    refresh: run,
    dispose() {
      disposed = true
      queued = false
      stop()
      unsubscribe()
    },
  }
}

/**
 * A server-only discovery seam for app boot and live reconciliation. It owns
 * no provider process and deliberately has no access to legacy desktop adapters.
 */
export function createServerHarnessSynchronizer(transport: Pick<SupercodeTransport, "listHarnessSessions">) {
  return {
    discover(directory?: string): Promise<SupercodeHarnessDiscovery> {
      return transport.listHarnessSessions(directory ? { directory } : undefined)
    },
  }
}

/**
 * Reconcile durable server-owned sessions with the GUI's live set. New server
 * sessions use their server id as the GUI id. A bridge record created by this
 * GUI keeps its local id so tabs and local persistence do not break; its
 * `providerSessionId` remains the canonical server id. Unmarked legacy
 * records are intentionally never adopted here.
 */
export function reconcileServerHarnessSessions(
  current: readonly Session[],
  discovered: SupercodeHarnessDiscovery,
): ServerHarnessReconciliation {
  // A fulfilled discovery is authoritative. Keep unbound drafts because they
  // have not been created on the server yet and therefore cannot be absent.
  const sessions = current.filter((session) => {
    if (!serverHarnessProvider(session) || !session.providerSessionId) return true
    return discovered.sessionIDs.includes(session.providerSessionId)
  })
  const bound: Session[] = []
  let changed = sessions.length !== current.length

  for (const source of discovered.sessions) {
    const existing = sessions.find(
      (session) =>
        serverHarnessProvider(session) === source.provider &&
        (session.providerSessionId === source.id || session.id === source.id),
    )
    const id = existing?.id ?? availableServerSessionID(source.id, sessions)
    const hydrated = hydrateServerHarnessSession(source, id, existing)
    bound.push(hydrated)

    if (existing) {
      const index = sessions.indexOf(existing)
      if (sameServerHarnessSession(existing, hydrated)) continue
      sessions[index] = hydrated
      changed = true
      continue
    }

    sessions.push(hydrated)
    changed = true
  }

  return { sessions, bound, changed }
}

/**
 * A discovery response can carry an older snapshot than a follower event that
 * arrived while its list/detail requests were in flight. Keep that live state
 * for one pass; the next quiet discovery remains authoritative.
 */
export function preserveLiveServerHarnessSessions(
  current: readonly Session[],
  reconciliation: ServerHarnessReconciliation,
  updatedServerSessionIDs: ReadonlySet<string>,
): ServerHarnessReconciliation {
  if (updatedServerSessionIDs.size === 0) return reconciliation
  const sessions = reconciliation.sessions.map((session) => {
    if (!session.providerSessionId || !updatedServerSessionIDs.has(session.providerSessionId)) return session
    return current.find((existing) => existing.id === session.id) ?? session
  })
  const bound = reconciliation.bound.map(
    (session) => sessions.find((existing) => existing.id === session.id) ?? session,
  )
  const changed = sessions.length !== current.length || sessions.some((session, index) => session !== current[index])
  return { sessions, bound, changed }
}

export function hydrateServerHarnessSession(
  source: SupercodeHarnessSession,
  id = source.id,
  existing?: Session,
): Session {
  const seed = existing ?? newServerHarnessSession(source.provider, source.directory)
  const {
    pendingQuestion: _pendingQuestion,
    backgroundTasks: _backgroundTasks,
    usageLimit: _usageLimit,
    ...base
  } = seed
  const active = source.detail.snapshot.run?.status === undefined && source.detail.snapshot.run !== undefined
  const responds = source.detail.capability.actions.respond
  const interaction = responds
    ? source.detail.snapshot.interactions.find((item) => item.status === "pending" && item.kind === "question")
    : undefined
  return {
    ...base,
    id,
    harness: source.provider,
    serverHarnessProvider: source.provider,
    cwd: source.directory,
    title: source.title?.trim() || base.title,
    providerSessionId: source.id,
    blocks: snapshotBlocks(source, responds),
    busy: active,
    turnReady: active && source.detail.snapshot.run?.dispatch === "acknowledged",
    ...(interaction
      ? {
          pendingQuestion: serverHarnessQuestionPrompt({
            requestId: serverHarnessPresentationRequestID(interaction.id),
            interactionID: interaction.id,
            prompt: interaction.prompt,
          }),
        }
      : {}),
  }
}

function availableServerSessionID(serverID: string, sessions: readonly Session[]): string {
  if (!sessions.some((session) => session.id === serverID)) return serverID
  const prefix = `server_${serverID}`
  if (!sessions.some((session) => session.id === prefix)) return prefix
  for (let suffix = 2; ; suffix += 1) {
    const candidate = `${prefix}_${suffix}`
    if (!sessions.some((session) => session.id === candidate)) return candidate
  }
}

function snapshotBlocks(source: SupercodeHarnessSession, responds: boolean): Block[] {
  const blocks: Block[] = source.detail.snapshot.transcript.map((entry): Block => {
    const id = `harness_${entry.runID}_${entry.ordinal}`
    if (entry.kind === "input") {
      return {
        id,
        role: "user" as const,
        text: entry.text,
        providerTurnId: entry.runID,
      }
    }
    if (entry.kind === "output") return { id, role: "assistant" as const, text: entry.text }
    if (entry.kind === "reasoning") return { id, role: "reasoning" as const, text: entry.text }
    return { id, role: "system" as const, text: entry.text, statusKey: id }
  })

  for (const interaction of source.detail.snapshot.interactions) {
    if (!responds) continue
    if (interaction.status !== "pending") continue
    if (interaction.kind === "question") continue
    blocks.push({
      id: `harness_${interaction.id}`,
      role: "approval",
      text: interaction.prompt,
      approval: { requestId: serverHarnessPresentationRequestID(interaction.id) },
    })
  }
  if (source.detail.snapshot.recoveryReason) {
    blocks.push({
      id: `harness_recovery_${source.id}`,
      role: "system",
      text: `Recovery required: ${source.detail.snapshot.recoveryReason}`,
      statusKey: `recovery_${source.id}`,
    })
  }
  return blocks
}

function sameServerHarnessSession(current: Session, next: Session): boolean {
  return (
    current.id === next.id &&
    current.harness === next.harness &&
    current.serverHarnessProvider === next.serverHarnessProvider &&
    current.cwd === next.cwd &&
    current.title === next.title &&
    current.providerSessionId === next.providerSessionId &&
    current.busy === next.busy &&
    current.turnReady === next.turnReady &&
    samePendingQuestion(current.pendingQuestion, next.pendingQuestion) &&
    sameBlocks(current.blocks, next.blocks)
  )
}

function samePendingQuestion(current: Session["pendingQuestion"], next: Session["pendingQuestion"]): boolean {
  if (current === next) return true
  if (!current || !next) return false
  return (
    current.requestId === next.requestId &&
    current.title === next.title &&
    current.autoResolveAt === next.autoResolveAt &&
    current.questions.length === next.questions.length &&
    current.questions.every((question, index) => {
      const other = next.questions[index]
      return (
        other !== undefined &&
        question.id === other.id &&
        question.header === other.header &&
        question.prompt === other.prompt &&
        question.multiSelect === other.multiSelect &&
        question.allowCustom === other.allowCustom &&
        question.options.length === other.options.length &&
        question.options.every((option, optionIndex) => {
          const otherOption = other.options[optionIndex]
          return (
            otherOption !== undefined &&
            option.id === otherOption.id &&
            option.label === otherOption.label &&
            option.description === otherOption.description
          )
        })
      )
    })
  )
}

function sameBlocks(current: readonly Block[], next: readonly Block[]): boolean {
  return (
    current.length === next.length &&
    current.every((block, index) => {
      const other = next[index]
      return (
        other !== undefined &&
        block.id === other.id &&
        block.role === other.role &&
        block.text === other.text &&
        block.providerTurnId === other.providerTurnId &&
        block.statusKey === other.statusKey &&
        block.approval?.requestId === other.approval?.requestId &&
        block.approval?.decided === other.approval?.decided
      )
    })
  )
}
