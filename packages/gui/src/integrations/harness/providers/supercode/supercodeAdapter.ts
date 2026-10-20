import { registerHarness, type HarnessAdapter, type TextPromptInput } from "../../core/registry"
import type { ApprovalDecision, HarnessEvent, SendTurnInput, SteerTurnInput } from "../../core/types"
import { applyGoal, readGoal, withGoal } from "../../../../features/sessions/model/goalCommand"
import { clearQuestionDraft } from "../../../../features/sessions/model/questionDraft"
import type { Block } from "../../../../features/sessions/model/session"
import {
  CUSTOM_OPTION_ID,
  type UserQuestion,
  type UserQuestionReply,
} from "../../../../features/sessions/model/userQuestion"
import { createSupercodeGit } from "./supercodeGit"
import { refreshSupercodeCatalog } from "./supercodeCatalog"
import { serverHarnessPresentationRequestID, serverHarnessQuestionPrompt } from "./serverHarnessInteraction"
import { answerFromReply, isQuestionForm, questionsFromForm } from "./supercodeQuestions"
import {
  createSupercodeTransport,
  eventsFromHarnessLog,
  eventsFromHarnessSnapshot,
  harnessTranscriptKey,
  type SupercodeHarnessEvent,
  type SupercodeHarnessLogEntry,
  type SupercodeHarnessProvider,
  type SupercodeHarnessSnapshot,
  type SupercodeTransport,
} from "./supercodeTransport"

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

type HarnessBoundSession = BoundSession & {
  transcript: Set<string>
  interactionIDs: Map<string, number>
  interactions: Map<number, string>
  interactionKinds: Map<string, "permission" | "question" | "approval">
  run: { id: string; text: string; launchID?: string } | null
}

export type SupercodeAdapterOptions = {
  /**
   * Selects the explicit server-native harness bridge. Omit it to preserve
   * the existing generic Supercode session transport, including model choice.
   */
  harnessProvider?: SupercodeHarnessProvider
}

export type SupercodeHarnessAdapter = HarnessAdapter & {
  /** Permanently remove the bound server session, then detach this client. */
  deleteSession(threadId: string): Promise<void>
}

const FORM_POLL_MS = 1000

const draftKey = (formID: string) => `form:${formID}`

/**
 * The Supercode adapter: the GUI's agent surface. The server owns sessions,
 * approvals and execution; this adapter only translates GUI turns into server
 * commands and server activity into harness events.
 */
export function createSupercodeAdapter(
  transport: SupercodeTransport,
  options?: SupercodeAdapterOptions,
): HarnessAdapter {
  if (options?.harnessProvider) return createSupercodeHarnessAdapter(transport, options.harnessProvider)
  return createNativeSupercodeAdapter(transport)
}

/**
 * The original generic server-session adapter. It is intentionally kept
 * separate from the external-harness path: arbitrary server models must not
 * be reinterpreted as Codex or Claude process launches.
 */
function createNativeSupercodeAdapter(transport: SupercodeTransport): HarnessAdapter {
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

  return {
    id: "supercode",
    runTextPrompt,
    ...createSupercodeGit(runTextPrompt),
    live: true,
    /**
     * Admits the prompt, then stays pending until the server reports the turn
     * settled. The UI clears `busy` when this resolves, so returning at
     * admission would misrepresent live server work as complete.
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
     * GUI must never interrupt a running session.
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
    bindSession(threadId: string, providerSessionId: string) {
      const bound = binding(threadId)
      bound.sessionId = providerSessionId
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

/**
 * A dedicated adapter mode for a configured, server-owned Codex or Claude
 * harness. The provider is selected by the caller, not by a model string or
 * any GUI-local launch setting.
 */
export function createSupercodeHarnessAdapter(
  transport: SupercodeTransport,
  provider: SupercodeHarnessProvider,
): SupercodeHarnessAdapter {
  const sessions = new Map<string, HarnessBoundSession>()

  const binding = (threadId: string): HarnessBoundSession => {
    const current = sessions.get(threadId)
    if (current) return current
    const created: HarnessBoundSession = {
      sessionId: "",
      cwd: "~",
      abort: null,
      settled: null,
      onEvent: null,
      questions: new Map(),
      nextRequest: 1,
      transcript: new Set(),
      interactionIDs: new Map(),
      interactions: new Map(),
      interactionKinds: new Map(),
      run: null,
    }
    sessions.set(threadId, created)
    return created
  }

  const ensureSession = async (input: SendTurnInput): Promise<string> => {
    const bound = binding(input.sessionId)
    bound.cwd = input.cwd
    if (bound.sessionId) return bound.sessionId
    const detail = await transport.createHarnessSession({
      provider,
      title: input.text.slice(0, 60),
      directory: input.cwd,
    })
    bound.sessionId = detail.snapshot.sessionID
    // The server session ID, rather than a provider resume token, is persisted.
    input.onEvent({ type: "session.providerBound", providerSessionId: bound.sessionId })
    return bound.sessionId
  }

  const resolveInteraction = async (bound: HarnessBoundSession | undefined, requestId: number, kind?: "question") => {
    if (!bound?.sessionId) return undefined
    const sessionID = bound.sessionId
    const detail = await transport.harnessDetail(sessionID)
    // A live event identifies the pending request, but only the latest server
    // action matrix authorizes this client to answer it.
    if (!detail.capability.actions.respond) return undefined
    const interactionID = bound.interactions.get(requestId)
    if (interactionID && (kind === undefined || bound.interactionKinds.get(interactionID) === kind)) {
      return { sessionID, interactionID }
    }
    const interaction = detail.snapshot.interactions.find(
      (item) =>
        item.status === "pending" &&
        serverHarnessPresentationRequestID(item.id) === requestId &&
        (kind === undefined || item.kind === kind),
    )
    return interaction ? { sessionID, interactionID: interaction.id } : undefined
  }

  const forward = (threadId: string, sessionID: string, onEvent: (event: HarnessEvent) => void): Promise<void> => {
    const bound = binding(threadId)
    bound.abort?.abort()
    const abort = new AbortController()
    bound.abort = abort
    let waitingForSnapshot = true
    let resolveSnapshot: () => void = () => undefined
    let rejectSnapshot: (reason?: unknown) => void = () => undefined
    const snapshotReady = new Promise<void>((resolve, reject) => {
      resolveSnapshot = resolve
      rejectSnapshot = reject
    })
    void transport
      .followHarness({
        sessionID,
        signal: abort.signal,
        onSnapshot(snapshot) {
          // The transport re-reads an atomic snapshot after a cursor or log
          // failure. Every snapshot is therefore authoritative, not merely
          // the first one after binding.
          for (const event of eventsFromHarnessSnapshot(snapshot, bound.transcript))
            relayHarnessEvent(bound, event, onEvent)
          for (const transcript of snapshot.transcript) bound.transcript.add(harnessTranscriptKey(transcript))
          settleHarnessSnapshot(bound, snapshot)
          waitingForSnapshot = false
          resolveSnapshot()
        },
        onEvent(entry) {
          if (entry.event.type === "harness.transcript.appended") {
            bound.transcript.add(harnessTranscriptKey(entry.event.data.transcript))
          }
          for (const event of eventsFromHarnessLog(entry)) relayHarnessEvent(bound, event, onEvent)
          settleHarnessLog(bound, entry)
        },
        onReconciliationError() {
          onEvent({
            type: "status",
            key: "harness.replay",
            text: "Harness activity updates failed; retrying reconciliation.",
          })
        },
      })
      .then(() => {
        if (waitingForSnapshot) rejectSnapshot(new Error("Server harness follow ended before its initial snapshot"))
      })
      .catch((error) => {
        if (waitingForSnapshot) rejectSnapshot(error)
      })
    return snapshotReady
  }

  const detach = (threadId: string, bound: HarnessBoundSession) => {
    bound.abort?.abort()
    bound.settled?.()
    sessions.delete(threadId)
  }

  return {
    id: "supercode",
    live: true,
    // Readiness currently qualifies interaction response, not a provider text
    // steer. Keep it unavailable in the GUI until an admitted action can be
    // surfaced dynamically rather than inferring it from adapter liveness.
    canSteer: false,
    async sendTurn(input: SendTurnInput) {
      const status = await transport.connect()
      if (status !== "connected") throw new Error("No Supercode server is connected")
      const sessionID = await ensureSession(input)
      const bound = binding(input.sessionId)
      const run = pendingHarnessRun(bound, input.text)
      let settle = () => undefined
      const settled = new Promise<void>((resolve) => {
        let done = false
        settle = () => {
          if (done) return
          done = true
          resolve()
        }
      })
      bound.settled = settle
      await forward(input.sessionId, sessionID, input.onEvent)
      try {
        const admitted = await transport.runHarness({ sessionID, text: input.text, id: run.id })
        if (bound.run?.id === run.id) bound.run = { ...bound.run, launchID: admitted.launchID }
        input.onAccepted?.()
        await settled
      } finally {
        if (bound.settled === settle) bound.settled = null
      }
    },
    async steerTurn(input: SteerTurnInput) {
      const bound = binding(input.sessionId)
      if (!bound.sessionId) return
      const detail = await transport.harnessDetail(bound.sessionId)
      // For a running harness, submit is the server's public text-input action
      // and is true only when its admitted launch evidence permits a steer.
      if (!detail.capability.actions.submit) return
      await transport.steerHarness({
        sessionID: bound.sessionId,
        text: input.text,
        ...(bound.run ? { id: bound.run.id } : {}),
      })
    },
    async cancelTurn(threadId: string) {
      const bound = sessions.get(threadId)
      if (!bound?.sessionId) return
      await transport.interruptHarness(bound.sessionId)
    },
    /** The server retains process ownership after this client detaches. */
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
      detach(threadId, bound)
    },
    async deleteSession(threadId: string) {
      const bound = sessions.get(threadId)
      if (!bound) return
      if (bound.sessionId) await transport.deleteSession(bound.sessionId)
      detach(threadId, bound)
    },
    bindSession(threadId: string, providerSessionId: string, _cwd: string, blocks?: readonly Block[]) {
      const bound = binding(threadId)
      if (bound.sessionId !== providerSessionId) bound.transcript.clear()
      bound.sessionId = providerSessionId
      for (const block of blocks ?? []) {
        const transcript = /^harness_(.+)_(\d+)$/.exec(block.id)
        if (transcript) bound.transcript.add(`${transcript[1]}:${transcript[2]}`)
      }
    },
    respondApproval(sessionId: string, requestId: number, decision: ApprovalDecision) {
      void resolveInteraction(sessions.get(sessionId), requestId)
        .then((interaction) => {
          if (!interaction) return
          return transport.respondHarnessInteraction({
            sessionID: interaction.sessionID,
            interactionID: interaction.interactionID,
            outcome: decision === "allow" ? "accepted" : "declined",
          })
        })
        .catch(() => undefined)
    },
    respondQuestion(sessionId: string, requestId: number, reply: UserQuestionReply) {
      const answer = questionAnswer(reply)
      void resolveInteraction(sessions.get(sessionId), requestId, "question")
        .then((interaction) => {
          if (!interaction) return
          return transport.respondHarnessInteraction({
            sessionID: interaction.sessionID,
            interactionID: interaction.interactionID,
            outcome: reply.kind === "answered" ? "accepted" : "declined",
            ...(answer ? { answer } : {}),
          })
        })
        .catch(() => undefined)
    },
  }
}

function relayHarnessEvent(
  bound: HarnessBoundSession,
  event: SupercodeHarnessEvent,
  onEvent: (event: HarnessEvent) => void,
): void {
  if (event.type === "harness.interaction.requested") {
    if (bound.interactionKinds.has(event.interactionID)) return
    const requestId = interactionRequestID(bound, event.interactionID)
    bound.interactionKinds.set(event.interactionID, event.kind)
    if (event.kind === "question") {
      const question = serverHarnessQuestionPrompt({
        requestId,
        interactionID: event.interactionID,
        prompt: event.prompt,
      })
      onEvent({ type: "question.asked", ...question })
      return
    }
    onEvent({
      type: "approval.requested",
      requestId,
      title: event.prompt,
      kind: event.kind,
    })
    return
  }
  if (event.type === "harness.interaction.resolved") {
    const requestId = interactionRequestID(bound, event.interactionID)
    if (bound.interactionKinds.get(event.interactionID) === "question") {
      onEvent({
        type: "question.resolved",
        requestId,
        decision: event.decision === "allow" ? "answered" : event.decision === "deny" ? "skipped" : "cancelled",
      })
      return
    }
    onEvent({
      type: "approval.resolved",
      requestId,
      decision: event.decision,
    })
    return
  }
  onEvent(event)
}

function pendingHarnessRun(bound: HarnessBoundSession, text: string) {
  if (bound.run?.text === text) return bound.run
  const run = { id: `hrun_${crypto.randomUUID().replaceAll("-", "")}`, text }
  bound.run = run
  return run
}

function settleHarnessSnapshot(bound: HarnessBoundSession, snapshot: SupercodeHarnessSnapshot) {
  const run = bound.run
  if (!run || snapshot.run?.id !== run.id) return
  if (
    snapshot.run.status === undefined &&
    snapshot.run.dispatch !== "indeterminate" &&
    snapshot.lifecycle !== "recovery-required" &&
    snapshot.launch?.status !== "recovery-required"
  )
    return
  settleHarnessRun(bound, run.id)
}

function settleHarnessLog(bound: HarnessBoundSession, entry: SupercodeHarnessLogEntry) {
  const run = bound.run
  if (!run) return
  if (
    (entry.event.type === "harness.run.terminalized" || entry.event.type === "harness.run.dispatch-indeterminate") &&
    entry.event.data.runID === run.id
  ) {
    settleHarnessRun(bound, run.id)
    return
  }
  if (entry.event.type === "harness.launch.recovery-required" && entry.event.data.launchID === run.launchID) {
    settleHarnessRun(bound, run.id)
  }
}

function settleHarnessRun(bound: HarnessBoundSession, id: string) {
  if (bound.run?.id !== id) return
  bound.run = null
  bound.settled?.()
}

function questionAnswer(reply: UserQuestionReply): string | undefined {
  if (reply.kind === "skipped") return undefined
  const custom = Object.values(reply.custom ?? {}).find((value) => value.trim())
  if (custom) return custom.trim()
  return Object.values(reply.answers)
    .flat()
    .find((value) => value !== CUSTOM_OPTION_ID && value.trim())
    ?.trim()
}

/** Stable across reconnects so a restored pending interaction can still be answered. */
function interactionRequestID(bound: HarnessBoundSession, interactionID: string): number {
  const existing = bound.interactionIDs.get(interactionID)
  if (existing !== undefined) return existing
  let candidate = serverHarnessPresentationRequestID(interactionID)
  while (bound.interactions.has(candidate) && bound.interactions.get(candidate) !== interactionID) {
    candidate = candidate === 2_147_483_647 ? 1 : candidate + 1
  }
  bound.interactionIDs.set(interactionID, candidate)
  bound.interactions.set(candidate, interactionID)
  return candidate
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

const defaultSupercodeAdapter = () => createSupercodeAdapter(createSupercodeTransport())

let registered = false

export function ensureSupercodeRegistered(): void {
  if (registered) return
  registerHarness(defaultSupercodeAdapter())
  registered = true
}
