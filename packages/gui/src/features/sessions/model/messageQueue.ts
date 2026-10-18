import { isPreparingHandoff } from "./handoff"
import { moveItem } from "../../../shared/lib/reorder"
import type { FollowUpBehavior } from "../../settings/model/settings"
import type { QueuedMessage, Session, TurnIntent } from "./session"

export function resolveFollowUpBehavior(
  session: Session,
  options: {
    intent: TurnIntent
    operatorCommand: boolean
    assistant: boolean
    steerable: boolean
    behavior: FollowUpBehavior
  },
): FollowUpBehavior {
  if (
    session.worktreePreparing ||
    options.intent === "plan" ||
    options.intent === "orchestrate" ||
    options.operatorCommand
  )
    return "queue"
  if (options.assistant) return options.steerable ? "steer" : "queue"
  return options.behavior
}

export function queuedHead(session: Session): QueuedMessage | undefined {
  return session.queuedMessages?.[0]
}

/** Hold auto-dispatch only while the item about to send is being edited. */
export function isEditingQueuedHead(session: Session): boolean {
  const head = queuedHead(session)
  return Boolean(head && session.editingQueuedMessageId === head.id)
}

export function dequeueQueuedMessage(session: Session, messageId: string): Session {
  const message = session.queuedMessages?.find((entry) => entry.id === messageId)
  if (!message || session.sendingQueuedMessageId === messageId) return session
  const queuedMessages = (session.queuedMessages ?? []).filter((message) => message.id !== messageId)
  return {
    ...session,
    queuedMessages: queuedMessages.length > 0 ? queuedMessages : undefined,
    queueStatus: queuedMessages.length > 0 ? session.queueStatus : undefined,
    editingQueuedMessageId: session.editingQueuedMessageId === messageId ? undefined : session.editingQueuedMessageId,
  }
}

export function updateQueuedMessage(
  session: Session,
  messageId: string,
  update: Pick<QueuedMessage, "text" | "attachments">,
): Session {
  const message = session.queuedMessages?.find((entry) => entry.id === messageId)
  if (
    !message ||
    message.assistantSessionCompletion ||
    session.sendingQueuedMessageId === messageId ||
    (!update.text.trim() && update.attachments.length === 0)
  ) {
    return session
  }
  return {
    ...session,
    queuedMessages: session.queuedMessages?.map((entry) =>
      entry.id === messageId ? { ...entry, ...update, error: undefined } : entry,
    ),
    editingQueuedMessageId: undefined,
  }
}

export function canMoveQueuedMessage(
  messages: QueuedMessage[],
  messageId: string,
  direction: -1 | 1,
  sendingId?: string,
): boolean {
  const from = messages.findIndex((entry) => entry.id === messageId)
  const message = messages[from]
  const destination = messages[from + direction]
  return Boolean(
    message &&
      destination &&
      message.id !== sendingId &&
      destination.id !== sendingId &&
      !message.assistantSessionCompletion &&
      !destination.assistantSessionCompletion,
  )
}

export function moveQueuedMessage(session: Session, messageId: string, direction: -1 | 1): Session {
  const queuedMessages = session.queuedMessages
  if (!queuedMessages || !canMoveQueuedMessage(queuedMessages, messageId, direction, session.sendingQueuedMessageId)) {
    return session
  }
  const from = queuedMessages.findIndex((entry) => entry.id === messageId)
  return {
    ...session,
    queuedMessages: moveItem(queuedMessages, from, from + direction),
  }
}

/**
 * True when the idle session can send its queued head as a new turn.
 * Busy / paused / resuming / usage-limited / preparing-handoff /
 * editing-the-head all wait.
 */
export function canDispatchQueuedHead(session: Session): boolean {
  if (session.busy) return false
  if (session.worktreePreparing || session.worktreeRemoved) return false
  if (session.usageLimit) return false
  if (session.queueStatus === "paused" || session.queueStatus === "resuming") {
    return false
  }
  const head = queuedHead(session)
  if (!head) return false
  if (isEditingQueuedHead(session)) return false
  if (isPreparingHandoff(session)) return false
  return true
}

export function canAutoSteerQueuedHead(session: Session, behavior: FollowUpBehavior): boolean {
  return behavior === "steer" && canSteerQueuedHead(session)
}

/** Assistants deliver one waiting follow-up at a time after the provider is ready. */
export function canSteerQueuedHead(session: Session): boolean {
  const head = queuedHead(session)
  return (
    !!head &&
    !head.assistantSessionCompletion &&
    !!session.busy &&
    !!session.turnReady &&
    !session.worktreePreparing &&
    !session.worktreeRemoved &&
    !session.pendingSwitch &&
    !session.usageLimit &&
    !(session.pendingQuestion && session.pendingQuestion.autoResolveAt == null) &&
    session.queueStatus !== "paused" &&
    session.queueStatus !== "resuming" &&
    !isEditingQueuedHead(session) &&
    !isPreparingHandoff(session) &&
    head.intent !== "plan" &&
    head.intent !== "orchestrate"
  )
}

/** Resolve a queued row for auto-dispatch (head, idle) or an explicit Steer. */
export function queuedMessageForSubmit(
  session: Session,
  messageId: string,
  mode: "dispatch" | "steer",
): QueuedMessage | undefined {
  const message = session.queuedMessages?.find((entry) => entry.id === messageId)
  if (!message) return undefined
  if (mode === "steer") return message.assistantSessionCompletion ? undefined : message
  if (queuedHead(session)?.id !== messageId) return undefined
  if (!canDispatchQueuedHead(session)) return undefined
  return message
}
