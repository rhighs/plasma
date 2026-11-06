export * as SubagentCompletion from "./subagent-completion.js"

import { Effect } from "effect"
import type { Job } from "../job.js"
import type { Session } from "../session.js"
import { Task } from "../task.js"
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
    readonly started_at?: number
    recovery: Extract<Job.Recovery, { kind: "subagent" }>
    /** False parks the notice; an Effect atomically applies a recovered wake after admission. */
    resume?: false | Effect.Effect<boolean>
  },
) {
  if (input.status === "running") return
  const recovery = input.recovery
  const task =
    recovery.taskID === null
      ? undefined
      : yield* tasks.settle(recovery.childSessionID, {
          ...(recovery.taskID ? { taskID: Task.ID.make(recovery.taskID) } : {}),
          status: input.status,
          ...(input.output !== undefined ? { output: input.output } : {}),
          ...(input.error !== undefined ? { error: input.error } : {}),
          ...(input.started_at !== undefined ? { jobStarted: input.started_at } : {}),
        })
  const taskID = recovery.taskID ?? task?.id
  const status = input.status === "completed" && task?.status === "failed" ? "error" : input.status
  const text =
    status === "completed"
      ? (input.output ?? NO_TEXT)
      : status === "error"
        ? (task?.error ?? input.error ?? "Subagent failed")
        : input.status === "timed_out"
          ? `Subagent timed out and was interrupted: ${input.error ?? "time limit exceeded"}`
          : "Subagent cancelled"
  if (status !== "completed" || input.output !== NO_NEW_RESULT) {
    const recovered = input.resume !== undefined
    const resume = !recovered && (yield* SessionBackgroundNotice.wakes(sessions, recovery.parentSessionID))
    const admitted = yield* sessions
      .synthetic({
        ...(input.notificationID ? { id: input.notificationID } : {}),
        sessionID: recovery.parentSessionID,
        ...(resume ? {} : { resume: false }),
        description: recovery.description,
        text: `<subagent sessionID="${recovery.childSessionID}"${taskID ? ` taskID="${taskID}"` : ""} state="${status}" description="${recovery.description}">\n${text}\n</subagent>`,
        metadata: {
          source: "subagent",
          childID: recovery.childSessionID,
          agent: recovery.agent,
          state: status,
          ...(taskID ? { taskID } : {}),
        },
      })
      // A deleted parent has nobody left to notify; the durable marker must still be released.
      .pipe(
        Effect.as(true),
        Effect.catchTag("Session.NotFoundError", () => Effect.succeed(false)),
      )
    if (
      admitted &&
      input.resume !== undefined &&
      input.resume !== false &&
      (yield* SessionBackgroundNotice.wakes(sessions, recovery.parentSessionID))
    )
      yield* input.resume
  }
  if (input.notificationID) yield* jobs.completeBackground(input.notificationID)
})
