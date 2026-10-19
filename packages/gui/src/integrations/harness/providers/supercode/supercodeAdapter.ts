import { registerHarness, type HarnessAdapter, type TextPromptInput } from "../../core/registry"
import type { ApprovalDecision, HarnessEvent, SendTurnInput, SteerTurnInput } from "../../core/types"
import { applyGoal, readGoal, withGoal } from "../../../../features/sessions/model/goalCommand"
import { refreshSupercodeCatalog } from "./supercodeCatalog"
import type { UserQuestion, UserQuestionReply } from "../../../../features/sessions/model/userQuestion"
import { clearQuestionDraft } from "../../../../features/sessions/model/questionDraft"
import { answerFromReply, isQuestionForm, questionsFromForm } from "./supercodeQuestions"
import { createSupercodeGit } from "./supercodeGit"
import { createSupercodeTransport, type SupercodeTransport } from "./supercodeTransport"

type BoundSession = {
  /** Provider-side session id. */
  sessionId: string
  cwd: string
  /** Local listener for this session; detaching aborts it, nothing else. */
  abort: AbortController | null
  /** Callback that releases a pending `sendTurn` when the turn settles. */
  settled: (() => void) | null
  onEvent: ((event: HarnessEvent) => void) | null
  questions: Map<number, { formID: string; questions: UserQuestion[]; expiresAt?: number }>
  nextRequest: number
}

const FORM_POLL_MS = 1000

const draftKey = (formID: string) => `form:${formID}`

/**
 * The Supercode adapter: the GUI's agent surface. The server owns sessions,
 * approvals and execution; this adapter only translates GUI turns into server
 * commands and server activity into harness events.
 */
export function createSupercodeAdapter(transport: SupercodeTransport): HarnessAdapter {
  const sessions = new Map<string, BoundSession>()

  const binding = (threadId: string): BoundSession => {
    const current = sessions.get(threadId)
    if (current) return current
    const created: BoundSession = {
      sessionId: "",
      cwd: "~",
      abort: null,
      settled: null,
      onEvent: null,
      questions: new Map(),
      nextRequest: 1,
    }
    sessions.set(threadId, created)
    return created
  }

  const ensureSession = async (input: SendTurnInput): Promise<string> => {
    const bound = binding(input.sessionId)
    bound.cwd = input.cwd
    if (bound.sessionId) return bound.sessionId
    const created = await transport.createSession({
      title: input.text.slice(0, 60),
      directory: input.cwd,
      model: modelRef(input.model, input.modelSettings),
    })
    bound.sessionId = created.id
    // The GUI persists provider session ids from this event; without it a
    // restart would start a second server-side conversation.
    input.onEvent({ type: "session.providerBound", providerSessionId: created.id })
    return created.id
  }

  const forward = (
    threadId: string,
    sessionID: string,
    onEvent: (event: HarnessEvent) => void,
    onSettled?: () => void,
  ) => {
    const bound = binding(threadId)
    bound.abort?.abort()
    const abort = new AbortController()
    bound.abort = abort
    return new Promise<void>((resolve, reject) => {
      let ready = false
      void transport
        .follow(
          sessionID,
          abort.signal,
          onEvent,
          onSettled,
          () => {
            ready = true
            resolve()
          },
          (state) => onEvent({ type: "status", key: "connection", text: connectionText[state] }),
        )
        .catch((err: unknown) => {
          if (!ready) return reject(err)
          onEvent({
            type: "session.error",
            message: err instanceof Error ? err.message : "Lost the Supercode session log",
          })
          onSettled?.()
        })
    })
  }

  const admitPrompt = async (input: { sessionID: string; text: string; skills?: readonly string[] }) => {
    const id = promptID()
    const send = () => transport.prompt({ ...input, id })
    await send().catch(async () => {
      await send().catch(() => {
        throw new Error(
          "Prompt delivery is unknown: the server may or may not have admitted it. Check the session before resending.",
        )
      })
    })
    return id
  }

  const pollForms = async (bound: BoundSession) => {
    const sessionID = bound.sessionId
    const onEvent = bound.onEvent
    if (!sessionID || !onEvent) return
    const pending = (await transport.forms(sessionID)).filter(isQuestionForm)
    const live = new Set(pending.map((form) => form.id))
    for (const [requestId, entry] of bound.questions) {
      if (live.has(entry.formID)) continue
      bound.questions.delete(requestId)
      clearQuestionDraft(draftKey(entry.formID))
      const expired = entry.expiresAt != null && Date.now() >= entry.expiresAt
      onEvent({ type: "question.resolved", requestId, decision: expired ? "expired" : "cancelled" })
    }
    const known = new Set([...bound.questions.values()].map((entry) => entry.formID))
    for (const form of pending) {
      if (known.has(form.id)) continue
      const questions = questionsFromForm(form)
      if (questions.length === 0) continue
      const requestId = bound.nextRequest++
      const expiresAt = typeof form.metadata?.expiresAt === "number" ? form.metadata.expiresAt : undefined
      bound.questions.set(requestId, { formID: form.id, questions, ...(expiresAt == null ? {} : { expiresAt }) })
      onEvent({
        type: "question.asked",
        requestId,
        title: form.title,
        questions,
        draftKey: draftKey(form.id),
        ...(expiresAt == null ? {} : { expiresAt }),
      })
    }
  }

  /**
   * An isolated side-question thread. The session is real and resumable:
   * asking again in the same thread continues the same server conversation.
   */
  const runTextPrompt = async (input: TextPromptInput): Promise<string> => {
    const status = await transport.connect()
    if (status !== "connected") throw new Error("No Supercode server is connected")

    const sessionID =
      input.threadId && input.threadId.length > 0
        ? input.threadId
        : (
            await transport.createSession({
              title: input.prompt.slice(0, 60),
              directory: input.cwd,
              model: modelRef(input.model, input.modelSettings),
            })
          ).id
    if (!input.threadId) input.onThreadId?.(sessionID)

    const abort = new AbortController()
    const onAbort = () => abort.abort()
    input.signal?.addEventListener("abort", onAbort, { once: true })

    let text = ""
    let done = false
    let settle: () => void = () => undefined
    const settled = new Promise<void>((resolve) => {
      settle = () => {
        if (done) return
        done = true
        resolve()
      }
    })
    let onReady: () => void = () => undefined
    let onReadyError: (error: unknown) => void = () => undefined
    const ready = new Promise<void>((resolve, reject) => {
      onReady = resolve
      onReadyError = reject
    })
    const follower = transport
      .follow(
        sessionID,
        abort.signal,
        (event) => {
          if (event.type === "message.delta") text += event.text
          input.onEvent?.(event)
        },
        settle,
        onReady,
      )
      .catch((error: unknown) => {
        onReadyError(error)
        settle()
      })

    try {
      await ready
      await transport.prompt({ sessionID, text: input.prompt })
      await (input.timeoutMs === undefined
        ? settled
        : Promise.race([settled, new Promise<void>((resolve) => setTimeout(resolve, input.timeoutMs))]))
      return text
    } finally {
      abort.abort()
      input.signal?.removeEventListener("abort", onAbort)
      void follower
    }
  }

  const gen = createSupercodeGit(runTextPrompt)

  return {
    id: "supercode",
    runTextPrompt,
    ...gen,
    live: true,
    /**
     * Admits the prompt, then stays pending until the server reports the turn
     * settled. The registry parks children and the UI clears `busy` when this
     * resolves, so returning at admission would interrupt live work.
     */
    async sendTurn(input: SendTurnInput) {
      const status = await transport.connect()
      if (status !== "connected") throw new Error("No Supercode server is connected")
      const sessionID = await ensureSession(input)
      const bound = binding(input.sessionId)
      const settled = new Promise<void>((resolve) => {
        let done = false
        const finish = () => {
          if (done) return
          done = true
          resolve()
        }
        bound.settled = finish
      })
      bound.onEvent = input.onEvent
      const ready = forward(input.sessionId, sessionID, input.onEvent, () => bound.settled?.())
      let timer: ReturnType<typeof setInterval> | undefined
      try {
        await ready
        const tick = () => void pollForms(bound).catch(() => undefined)
        timer = setInterval(tick, FORM_POLL_MS)
        tick()
        const messageID = await admitPrompt({ sessionID, text: input.text, skills: input.skillIDs })
        input.onEvent({ type: "turn.started", providerTurnId: messageID })
        input.onAccepted?.()
        await settled
      } finally {
        clearInterval(timer)
        bound.abort?.abort()
        bound.abort = null
        bound.settled = null
        bound.onEvent = null
        bound.questions.clear()
      }
    },
    respondQuestion(threadId: string, requestId: number, reply: UserQuestionReply) {
      const bound = sessions.get(threadId)
      const entry = bound?.questions.get(requestId)
      if (!bound || !entry || !bound.sessionId) return
      const sessionID = bound.sessionId
      const resolve = (decision: "answered" | "skipped" | "cancelled") => {
        bound.questions.delete(requestId)
        clearQuestionDraft(draftKey(entry.formID))
        bound.onEvent?.({
          type: "question.resolved",
          requestId,
          decision,
          ...(reply.kind === "answered" ? { reply } : {}),
        })
      }
      if (reply.kind === "skipped") {
        void transport
          .cancelForm({ sessionID, formID: entry.formID })
          .then(() => resolve("skipped"))
          .catch(() => undefined)
        return
      }
      void transport
        .replyForm({ sessionID, formID: entry.formID, answer: answerFromReply(entry.questions, reply) })
        .then(() => resolve("answered"))
        .catch((err: unknown) =>
          bound.onEvent?.({
            type: "status",
            text: `Could not send your answer: ${err instanceof Error ? err.message : String(err)}`,
          }),
        )
    },
    async steerTurn(input: SteerTurnInput) {
      const bound = binding(input.sessionId)
      if (!bound.sessionId) return
      await admitPrompt({ sessionID: bound.sessionId, text: input.text, skills: input.skillIDs })
    },
    /** The user asked to stop the turn; the server owns when that lands. */
    async cancelTurn(threadId: string) {
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) return
      await transport.interrupt(bound.sessionId)
    },
    /**
     * Detach locally only. The server owns execution, so parking or closing the
     * GUI must never interrupt a running session (R6: the GUI never owns one).
     */
    async stopSession(threadId: string) {
      const bound = sessions.get(threadId)
      if (!bound) return
      bound.abort?.abort()
      bound.abort = null
      bound.settled?.()
    },
    async forgetSession(threadId: string) {
      const bound = sessions.get(threadId)
      if (!bound) return
      bound.abort?.abort()
      bound.settled?.()
      sessions.delete(threadId)
    },
    bindSession(threadId: string, providerSessionId: string, cwd: string) {
      const bound = binding(threadId)
      bound.sessionId = providerSessionId
      bound.cwd = cwd
    },
    async switchModel(threadId, model, settings) {
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) throw new Error("No Supercode session is bound")
      const ref = modelRef(model, settings)
      if (!ref) throw new Error("Select a configured model before switching")
      await transport.switchModel({ sessionID: bound.sessionId, model: ref })
      const confirmed = await transport.sessionModel(bound.sessionId)
      if (
        !confirmed ||
        confirmed.providerID !== ref.providerID ||
        confirmed.id !== ref.id ||
        confirmed.variant !== ref.variant
      )
        throw new Error("The server did not confirm the selected model")
    },
    async readModel(threadId) {
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) throw new Error("No Supercode session is bound")
      return transport.sessionModel(bound.sessionId)
    },
    nativeHistory: {
      async preview(source, content) {
        const status = await transport.connect()
        if (status !== "connected") throw new Error("No Supercode server is connected")
        return transport.nativePreview({ source, content })
      },
      async import(source, content, cwd) {
        const status = await transport.connect()
        if (status !== "connected") throw new Error("No Supercode server is connected")
        const imported = await transport.nativeImport({ source, content, directory: cwd })
        const transcript = await transport.sessionTranscript(imported.session.id)
        return { deduped: imported.deduped, session: transcript.session, messages: transcript.messages }
      },
    },
    async forkSession(threadId, beforeMessageId) {
      const status = await transport.connect()
      if (status !== "connected") throw new Error("No Supercode server is connected")
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) throw new Error("No Supercode session is bound")
      return (await transport.forkSession({ sessionID: bound.sessionId, before: beforeMessageId })).id
    },
    respondApproval(sessionId: string, requestId: number, decision: ApprovalDecision) {
      const bound = sessions.get(sessionId)
      if (!bound?.sessionId) return
      const reply = decision === "allow" ? "once" : "reject"
      void transport
        .reply({ sessionID: bound.sessionId, requestID: String(requestId), decision: reply })
        .catch(() => undefined)
    },
    async runGoal(threadId, command) {
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) throw new Error("Send a message first; the goal belongs to a server session.")
      const status = await transport.connect()
      if (status !== "connected") throw new Error("No Supercode server is connected")
      const metadata = await transport.sessionMetadata(bound.sessionId)
      const change = applyGoal(readGoal(metadata), command)
      if (command.kind === "view") return change.message
      await transport.updateMetadata({ sessionID: bound.sessionId, metadata: withGoal(metadata, change.goal) })
      if (change.start && change.goal)
        await transport.synthetic({
          sessionID: bound.sessionId,
          text: change.start,
          description: `Goal set: ${change.goal.text}`,
          metadata: { goal: "start" },
        })
      return change.message
    },
    async refreshCatalog(directory) {
      await refreshSupercodeCatalog(transport, directory)
    },
    workerSnapshot(rootID) {
      return transport.workerSnapshot(rootID)
    },
    workerTranscript(sessionID) {
      return transport.workerTranscript(sessionID)
    },
    markWorkerViewed(sessionID, idle) {
      return transport.markViewed(sessionID, idle)
    },
    listSkills(directory) {
      return transport.skills(directory)
    },
    listSkillRoots(directory) {
      return transport.skillRoots(directory)
    },
    async inspectContext(threadId) {
      const bound = binding(threadId)
      if (!bound.sessionId) throw new Error("No Supercode session is bound")
      return transport.contextBreakdown(bound.sessionId)
    },
    goal: {
      async read(threadId) {
        const bound = sessions.get(threadId)
        if (!bound?.sessionId) return undefined
        return transport.sessionGoal(bound.sessionId)
      },
    },
    async compactContext(input) {
      const bound = binding(input.sessionId)
      if (!bound.sessionId) throw new Error("No Supercode session is bound")
      await transport.compact(bound.sessionId)
    },
  }
}

const connectionText = {
  live: "Connected",
  reconnecting: "Reconnecting",
  stale: "Out of sync",
  offline: "Offline",
}

const promptID = () => `msg_${crypto.randomUUID().replaceAll("-", "")}`

/** `supercode:provider/model` (or the fallback id) → the server's model ref. */
export function modelRef(
  model: string | undefined,
  settings?: Record<string, string>,
): { id: string; providerID: string; variant?: string } | undefined {
  if (!model) return undefined
  const value = model.startsWith("supercode:") ? model.slice("supercode:".length) : model
  if (value === "default" || value.length === 0) return undefined
  const slash = value.indexOf("/")
  if (slash < 0) return undefined
  return {
    id: value.slice(slash + 1),
    providerID: value.slice(0, slash),
    ...(settings?.variant ? { variant: settings.variant } : {}),
  }
}

export const defaultSupercodeAdapter = () => createSupercodeAdapter(createSupercodeTransport())

let registered = false

/** Registers the Supercode entry. Idempotent, like the other adapters. */
export function ensureSupercodeRegistered(): void {
  if (registered) return
  registerHarness(defaultSupercodeAdapter())
  registered = true
}
