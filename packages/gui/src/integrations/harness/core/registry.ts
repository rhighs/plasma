import type {
  Block,
  HarnessId,
  ServerHarnessProvider,
  TaskListMeta,
  TurnIntent,
} from "../../../features/sessions/model/session"
import { isServerHarnessProvider } from "../../../features/sessions/model/harnessIds"
import type { UserQuestionReply } from "../../../features/sessions/model/userQuestion"
import type { NativeCommandProvider } from "./nativeCommands"
import type {
  ApprovalDecision,
  CompactContextInput,
  HarnessEvent,
  RewindLastTurnInput,
  RewindLastTurnResult,
  SendTurnInput,
  SteerTurnInput,
} from "./types"

/** One-shot, isolated text generation shared by titles and side questions. */
export type TextPromptInput = {
  cwd: string
  /** Selects the configured server-owned Codex/Claude adapter, never a local CLI. */
  serverHarnessProvider?: ServerHarnessProvider
  model?: string
  modelSettings?: Record<string, string>
  threadId?: string
  onThreadId?: (threadId: string) => void
  intent?: TurnIntent
  prompt: string
  timeoutMs?: number
  signal?: AbortSignal
  onEvent?: (event: HarnessEvent) => void
}

/**
 * Lifecycle contract for a live harness adapter.
 * App.tsx dispatches through the registry instead of harness-specific branches.
 */
export type HarnessAdapter = {
  id: HarnessId
  /** True when this adapter can run live turns. */
  live: boolean
  /** False when the harness cannot accept a follow-up while a turn is running. Default: same as live. */
  canSteer?: boolean
  commands?: NativeCommandProvider
  sendTurn(input: SendTurnInput): Promise<void>
  /** Trigger provider-owned compaction outside Supercode's normal user-turn path. */
  compactContext?(input: CompactContextInput): Promise<void>
  /** Rewind provider state so the last user turn can be replaced. */
  rewindLastTurn?(input: RewindLastTurnInput): Promise<RewindLastTurnResult>
  steerTurn(input: SteerTurnInput): Promise<void>
  cancelTurn(sessionId: string): Promise<void>
  respondApproval(sessionId: string, requestId: number, decision: ApprovalDecision): void
  respondQuestion?(sessionId: string, requestId: number, reply: UserQuestionReply): void
  /** Keep a timed question open once the user starts answering it. */
  keepQuestionOpen?(sessionId: string, requestId: number): void
  /** Detach the local event follower while the server retains the session. */
  stopSession(sessionId: string): Promise<void>
  /** Drop the local binding when the GUI forgets a session. */
  forgetSession(sessionId: string): Promise<void>
  /** Permanently remove a server-owned session before dropping its local binding. */
  deleteSession?(sessionId: string): Promise<void>
  /** Seed resume state from a restored Supercode session. */
  bindSession(threadId: string, providerSessionId: string, cwd: string): void
  /** Seed provider task state from a restored session's persisted panels. */
  restoreTaskLists?(threadId: string, lists: TaskListMeta[]): void
  /** Run an isolated, read-only prompt without mutating the main session. */
  runTextPrompt?(input: TextPromptInput): Promise<string>
}

const adapters = new Map<HarnessId, HarnessAdapter>()
const serverHarnessAdapters = new Map<ServerHarnessProvider, HarnessAdapter>()
const sessionRoutes = new Map<string, Map<HarnessId, ServerHarnessProvider | undefined>>()

const sessionOperationTails = new Map<string, Promise<void>>()
const sessionSteerTails = new Map<string, Promise<void>>()
const activeTurnSessions = new Set<string>()

function queueSessionOperation<T>(sessionId: string, operation: () => Promise<T>): Promise<T> {
  const previous = sessionOperationTails.get(sessionId) ?? Promise.resolve()
  const current = previous.catch(() => undefined).then(operation)
  const settled = current.then(
    () => undefined,
    () => undefined,
  )
  sessionOperationTails.set(sessionId, settled)
  void settled.then(() => {
    if (sessionOperationTails.get(sessionId) === settled) {
      sessionOperationTails.delete(sessionId)
    }
  })
  return current
}

function queueSteerOperation<T>(sessionId: string, operation: () => Promise<T>): Promise<T> {
  const previousSteer = sessionSteerTails.get(sessionId) ?? Promise.resolve()
  const nonSteerOperationBarrier = activeTurnSessions.has(sessionId)
    ? Promise.resolve()
    : (sessionOperationTails.get(sessionId) ?? Promise.resolve())
  const current = Promise.all([
    previousSteer.catch(() => undefined),
    nonSteerOperationBarrier.catch(() => undefined),
  ]).then(operation)
  const settled = current.then(
    () => undefined,
    () => undefined,
  )
  sessionSteerTails.set(sessionId, settled)
  void settled.then(() => {
    if (sessionSteerTails.get(sessionId) === settled) {
      sessionSteerTails.delete(sessionId)
    }
  })
  return current
}

export function registerHarness(adapter: HarnessAdapter): void {
  if (isServerHarnessProvider(adapter.id)) {
    throw new Error(`${adapter.id} must be registered as a server-owned harness`)
  }
  adapters.set(adapter.id, adapter)
}

/**
 * Server harness adapters are intentionally separate from the legacy adapter
 * map: both may be Codex or Claude, but only this map may handle a session
 * explicitly marked as server-owned.
 */
export function registerServerHarness(provider: ServerHarnessProvider, adapter: HarnessAdapter): void {
  if (adapter.id !== "supercode") {
    throw new Error(`${provider} must be registered through the Supercode server bridge`)
  }
  serverHarnessAdapters.set(provider, adapter)
}

export function getHarness(id: HarnessId): HarnessAdapter | undefined {
  if (isServerHarnessProvider(id)) return undefined
  return adapters.get(id)
}

export function requireHarness(id: HarnessId): HarnessAdapter {
  const adapter = getHarness(id)
  if (!adapter) {
    if (isServerHarnessProvider(id)) {
      throw new Error(`Legacy ${id} sessions are read-only; start a new server-owned session to continue`)
    }
    throw new Error(`No harness adapter registered for "${id}"`)
  }
  return adapter
}

function adapterFor(harness: HarnessId, serverHarnessProvider?: ServerHarnessProvider): HarnessAdapter | undefined {
  if (isServerHarnessProvider(harness)) {
    if (serverHarnessProvider !== harness) return undefined
    const adapter = serverHarnessAdapters.get(serverHarnessProvider)
    return adapter?.id === "supercode" ? adapter : undefined
  }
  if (serverHarnessProvider) return undefined
  return adapters.get(harness)
}

function requireAdapter(harness: HarnessId, serverHarnessProvider?: ServerHarnessProvider): HarnessAdapter {
  const adapter = adapterFor(harness, serverHarnessProvider)
  if (adapter) return adapter
  if (isServerHarnessProvider(harness)) {
    throw new Error(`Legacy ${harness} sessions are read-only; start a new server-owned session to continue`)
  }
  if (serverHarnessProvider) {
    throw new Error(`No server-owned ${serverHarnessProvider} harness adapter is registered`)
  }
  throw new Error(`No harness adapter registered for "${harness}"`)
}

function adapterForSession(harness: HarnessId, sessionId: string): HarnessAdapter | undefined {
  return adapterFor(harness, sessionRoutes.get(sessionId)?.get(harness))
}

function rememberSessionRoute(
  harness: HarnessId,
  sessionId: string,
  serverHarnessProvider?: ServerHarnessProvider,
): void {
  if (serverHarnessProvider && serverHarnessProvider !== harness)
    throw new Error("A server harness provider must match the selected harness")
  const routes = sessionRoutes.get(sessionId) ?? new Map<HarnessId, ServerHarnessProvider | undefined>()
  routes.set(harness, serverHarnessProvider)
  sessionRoutes.set(sessionId, routes)
}

function forgetSessionRoute(harness: HarnessId, sessionId: string): void {
  const routes = sessionRoutes.get(sessionId)
  if (!routes) return
  routes.delete(harness)
  if (routes.size === 0) sessionRoutes.delete(sessionId)
}

export function isLiveHarness(id: HarnessId, serverHarnessProvider?: ServerHarnessProvider): boolean {
  return adapterFor(id, serverHarnessProvider)?.live === true
}

export function listHarnesses(): HarnessAdapter[] {
  return [...adapters.values()]
}

export function sendHarnessTurn(input: SendTurnInput & { harness: HarnessId }) {
  return queueSessionOperation(input.sessionId, async () => {
    const adapter = requireAdapter(input.harness, input.serverHarnessProvider)
    if (!adapter.live) {
      throw new Error(`${input.harness} is not connected yet`)
    }
    rememberSessionRoute(input.harness, input.sessionId, input.serverHarnessProvider)
    activeTurnSessions.add(input.sessionId)
    try {
      await adapter.sendTurn({
        ...input,
        onAccepted: () => {
          input.onEvent({ type: "turn.ready" })
          input.onAccepted?.()
        },
      })
    } finally {
      activeTurnSessions.delete(input.sessionId)
    }
  })
}

export function canCompactHarnessContext(id: HarnessId, serverHarnessProvider?: ServerHarnessProvider): boolean {
  const adapter = adapterFor(id, serverHarnessProvider)
  return adapter?.live === true && adapter.compactContext != null
}

export function compactHarnessContext(input: CompactContextInput & { harness: HarnessId }): Promise<void> {
  return queueSessionOperation(input.sessionId, async () => {
    const adapter = requireAdapter(input.harness, input.serverHarnessProvider)
    if (!adapter.live) {
      throw new Error(`${input.harness} is not connected yet`)
    }
    if (!adapter.compactContext) {
      throw new Error(`${input.harness} does not support manual compaction`)
    }
    rememberSessionRoute(input.harness, input.sessionId, input.serverHarnessProvider)
    await adapter.compactContext(input)
  })
}

export function canSteerHarness(id: HarnessId, serverHarnessProvider?: ServerHarnessProvider): boolean {
  const adapter = adapterFor(id, serverHarnessProvider)
  if (!adapter?.live) return false
  return adapter.canSteer !== false
}

export function canRewindHarnessLastTurn(id: HarnessId, serverHarnessProvider?: ServerHarnessProvider): boolean {
  const adapter = adapterFor(id, serverHarnessProvider)
  return adapter?.live === true && adapter.rewindLastTurn != null
}

export function rewindHarnessLastTurn(
  input: RewindLastTurnInput & { harness: HarnessId },
): Promise<RewindLastTurnResult> {
  return queueSessionOperation(input.sessionId, async () => {
    const adapter = requireAdapter(input.harness, input.serverHarnessProvider)
    if (!adapter.rewindLastTurn) {
      throw new Error(`${input.harness} does not support editing the last message`)
    }
    rememberSessionRoute(input.harness, input.sessionId, input.serverHarnessProvider)
    return adapter.rewindLastTurn(input)
  })
}

export function steerHarnessTurn(input: SteerTurnInput & { harness: HarnessId }): Promise<void> {
  return queueSteerOperation(input.sessionId, async () => {
    const adapter = requireAdapter(input.harness, input.serverHarnessProvider)
    if (!adapter.live) {
      throw new Error(`${input.harness} is not connected yet`)
    }
    rememberSessionRoute(input.harness, input.sessionId, input.serverHarnessProvider)
    await adapter.steerTurn(input)
  })
}

export async function cancelHarnessTurn(harness: HarnessId, sessionId: string): Promise<void> {
  const adapter = adapterForSession(harness, sessionId)
  if (!adapter?.live) return
  await adapter.cancelTurn(sessionId)
}

export function respondHarnessApproval(
  harness: HarnessId,
  sessionId: string,
  requestId: number,
  decision: ApprovalDecision,
): void {
  adapterForSession(harness, sessionId)?.respondApproval(sessionId, requestId, decision)
}

export function respondHarnessQuestion(
  harness: HarnessId,
  sessionId: string,
  requestId: number,
  reply: UserQuestionReply,
): void {
  adapterForSession(harness, sessionId)?.respondQuestion?.(sessionId, requestId, reply)
}

export function keepHarnessQuestionOpen(harness: HarnessId, sessionId: string, requestId: number): void {
  adapterForSession(harness, sessionId)?.keepQuestionOpen?.(sessionId, requestId)
}

export async function stopHarnessSession(harness: HarnessId, sessionId: string): Promise<void> {
  const adapter = adapterForSession(harness, sessionId)
  if (!adapter?.live) return
  await adapter.stopSession(sessionId)
}

export async function forgetHarnessSession(harness: HarnessId, sessionId: string): Promise<void> {
  const adapter = adapterForSession(harness, sessionId)
  if (!adapter) {
    forgetSessionRoute(harness, sessionId)
    return
  }
  try {
    await adapter.forgetSession(sessionId)
  } finally {
    forgetSessionRoute(harness, sessionId)
  }
}

/**
 * Delete only an explicitly server-owned harness session. Forgetting a session
 * remains a local detach so idle parking and legacy transcript cleanup cannot
 * accidentally remove anything from the server.
 */
export async function deleteHarnessSession(input: {
  harness: HarnessId
  sessionId: string
  serverHarnessProvider?: ServerHarnessProvider
  providerSessionId?: string
  cwd?: string
  /** True only for an empty, idle draft that never reached the server. */
  neverAdmitted?: boolean
}): Promise<void> {
  const routedProvider = sessionRoutes.get(input.sessionId)?.get(input.harness)
  const provider = routedProvider ?? input.serverHarnessProvider
  if (!isServerHarnessProvider(input.harness) || provider !== input.harness) return
  if (routedProvider && routedProvider !== provider) return
  const providerSessionId = input.providerSessionId
  if (!providerSessionId) {
    if (!routedProvider && input.neverAdmitted) return
    throw new Error(`The server-owned ${provider} session is not bound for deletion`)
  }

  const adapter = serverHarnessAdapters.get(provider)
  const deleteSession = adapter?.deleteSession
  if (!adapter || !deleteSession) {
    throw new Error(`No server-owned ${provider} deletion bridge is available`)
  }

  await queueSessionOperation(input.sessionId, async () => {
    const currentProvider = sessionRoutes.get(input.sessionId)?.get(input.harness)
    if (!currentProvider) {
      rememberSessionRoute(input.harness, input.sessionId, provider)
      adapter.bindSession(input.sessionId, providerSessionId, input.cwd ?? "~")
    }
    if (currentProvider && currentProvider !== provider) return
    await deleteSession(input.sessionId)
    forgetSessionRoute(input.harness, input.sessionId)
  })
}

export function bindHarnessSession(
  harness: HarnessId,
  threadId: string,
  providerSessionId: string,
  cwd: string,
  /** Restored transcript, so the adapter can reseed its task state. */
  blocks?: Block[],
  serverHarnessProvider?: ServerHarnessProvider,
): void {
  const adapter = requireAdapter(harness, serverHarnessProvider)
  rememberSessionRoute(harness, threadId, serverHarnessProvider)
  adapter.bindSession(threadId, providerSessionId, cwd)
  if (!blocks || !adapter?.restoreTaskLists) return
  const lists = blocks.flatMap((block) => (block.role === "tasks" && block.taskList ? [block.taskList] : []))
  if (lists.length > 0) adapter.restoreTaskLists(threadId, lists)
}

export function canRunHarnessTextPrompt(harness: HarnessId, serverHarnessProvider?: ServerHarnessProvider): boolean {
  const adapter = adapterFor(harness, serverHarnessProvider)
  return adapter?.live === true && adapter.runTextPrompt != null
}

function cancelledTextPrompt(): Error {
  return new Error("By-the-way request cancelled")
}

export async function runHarnessTextPrompt(input: TextPromptInput & { harness: HarnessId }): Promise<string> {
  const adapter = requireAdapter(input.harness, input.serverHarnessProvider)
  if (!adapter.live) {
    throw new Error(`${input.harness} is not connected yet`)
  }
  if (!adapter.runTextPrompt) {
    throw new Error(`${input.harness} does not support isolated text prompts`)
  }

  const signal = input.signal
  if (signal?.aborted) {
    throw cancelledTextPrompt()
  }

  const run = adapter.runTextPrompt(input)
  if (!signal) {
    return run
  }

  let abortHandler: (() => void) | undefined
  const abortPromise = new Promise<never>((_, reject) => {
    abortHandler = () => {
      reject(cancelledTextPrompt())
    }
    signal.addEventListener("abort", abortHandler, { once: true })
    if (signal.aborted) abortHandler()
  })
  try {
    return await Promise.race([run, abortPromise])
  } finally {
    if (abortHandler) signal.removeEventListener("abort", abortHandler)
  }
}
