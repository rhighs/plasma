export * as SubagentCompletion from "./subagent-completion.js"

import { Effect } from "effect"
import type { Job } from "../job.js"
import type { Session } from "../session.js"
import type { Task } from "../task.js"
import type { SessionMessage } from "./message.js"
import { SessionBackgroundNotice } from "./background-notice.js"

export const NO_TEXT = "Subagent completed without a text response."

/** Completed output of a busy period that produced nothing the parent has not already seen. */
export const NO_NEW_RESULT = ""

export function text(message: SessionMessage.Info | undefined) {
  if (message?.type !== "assistant") return NO_TEXT
  return (
    message.content
      .filter((part) => part.type === "text")
      .map((part) => part.text)
      .join("") || NO_TEXT
  )
}

export const deliver = Effect.fnUntraced(function* (
  sessions: Pick<Session.Interface, "synthetic" | "get" | "active">,
  jobs: Pick<Job.Interface, "completeBackground">,
  tasks: Pick<Task.Interface, "settle">,
  input: Pick<Job.Info, "status" | "output" | "error" | "notificationID"> & {
    recovery: Extract<Job.Recovery, { kind: "subagent" }>
    resume?: boolean
  },
) {
  if (input.status === "running") return
  const recovery = input.recovery
  const task = yield* tasks.settle(recovery.childSessionID, {
    status: input.status,
    ...(input.output !== undefined ? { output: input.output } : {}),
    ...(input.error !== undefined ? { error: input.error } : {}),
  })
  const text =
    input.status === "completed"
      ? (input.output ?? NO_TEXT)
      : input.status === "error"
        ? (input.error ?? "Subagent failed")
        : input.status === "timed_out"
          ? `Subagent timed out and was interrupted: ${input.error ?? "time limit exceeded"}`
          : "Subagent cancelled"
  if (input.status !== "completed" || input.output !== NO_NEW_RESULT) {
    const resume = input.resume !== false && (yield* SessionBackgroundNotice.wakes(sessions, recovery.parentSessionID))
    yield* sessions
      .synthetic({
        ...(input.notificationID ? { id: input.notificationID } : {}),
        sessionID: recovery.parentSessionID,
        ...(resume ? {} : { resume: false }),
        description: recovery.description,
        text: `<subagent sessionID="${recovery.childSessionID}"${task ? ` taskID="${task.id}"` : ""} state="${input.status}" description="${recovery.description}">\n${text}\n</subagent>`,
        metadata: {
          source: "subagent",
          childID: recovery.childSessionID,
          agent: recovery.agent,
          state: input.status,
          ...(task ? { taskID: task.id } : {}),
        },
      })
      // A deleted parent has nobody left to notify; the durable marker must still be released.
      .pipe(Effect.catchTag("Session.NotFoundError", () => Effect.void))
  }
  if (input.notificationID) yield* jobs.completeBackground(input.notificationID)
})
