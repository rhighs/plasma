import { Mailbox } from "@supercode/schema/mailbox"
import { Session } from "@supercode/schema/session"
import { Task } from "@supercode/schema/task"
import { Team } from "@supercode/schema/team"
import { Workflow } from "@supercode/schema/workflow"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { ConflictError, InvalidRequestError, SessionNotFoundError, UnknownError } from "../errors.js"

export class TaskNotFoundError extends Schema.TaggedError<TaskNotFoundError>()(
  "TaskNotFoundError",
  { taskID: Schema.String, message: Schema.String },
  { httpApiStatus: 404 },
) {}

export class WorkflowRunNotFoundError extends Schema.TaggedError<WorkflowRunNotFoundError>()(
  "WorkflowRunNotFoundError",
  { runID: Schema.String, message: Schema.String },
  { httpApiStatus: 404 },
) {}

const docs = (identifier: string, summary: string, description: string) =>
  OpenApi.annotations({ identifier, summary, description })

const RunParams = { runID: Workflow.RunID }
const RunErrors = [WorkflowRunNotFoundError, ConflictError, InvalidRequestError]

export const TaskGroup = HttpApiGroup.make("server.task")
  .add(
    HttpApiEndpoint.get("task.list", "/api/session/:sessionID/task", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Task.Info) }),
      error: SessionNotFoundError,
    }).annotateMerge(docs("task.list", "List tasks", "Tasks a session started: subagents, workflow tasks and teammates.")),
  )
  .add(
    HttpApiEndpoint.get("task.get", "/api/task/:taskID", {
      params: { taskID: Task.ID },
      success: Task.Info,
      error: TaskNotFoundError,
    }).annotateMerge(docs("task.get", "Get task", "Retrieve one task.")),
  )
  .add(
    HttpApiEndpoint.post("task.cancel", "/api/task/:taskID/cancel", {
      params: { taskID: Task.ID },
      success: Task.Info,
      error: TaskNotFoundError,
    }).annotateMerge(docs("task.cancel", "Cancel task", "Stop a task's session and mark the task cancelled.")),
  )
  .annotateMerge(OpenApi.annotations({ title: "task", description: "Tasks subagents, workflows and teammates run as." }))

export const MailboxGroup = HttpApiGroup.make("server.mailbox")
  .add(
    HttpApiEndpoint.get("mailbox.list", "/api/session/:sessionID/mailbox", {
      params: { sessionID: Session.ID },
      query: Schema.Struct({ unread: Schema.optional(Schema.Literals(["true", "false"])) }),
      success: Schema.Struct({ data: Schema.Array(Mailbox.Info) }),
      error: SessionNotFoundError,
    }).annotateMerge(docs("mailbox.list", "List messages", "Messages sent to a session.")),
  )
  .add(
    HttpApiEndpoint.post("mailbox.send", "/api/session/:sessionID/mailbox", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        text: Schema.String,
        kind: Schema.optional(Mailbox.Kind),
        replyTo: Schema.optional(Mailbox.ID),
      }),
      success: Mailbox.Info,
      error: SessionNotFoundError,
    }).annotateMerge(docs("mailbox.send", "Send message", "Send a durable message to a session from the user.")),
  )
  .annotateMerge(OpenApi.annotations({ title: "mailbox", description: "Durable messages between sessions." }))

export const WorkflowGroup = HttpApiGroup.make("server.workflow")
  .add(
    HttpApiEndpoint.get("workflow.definition.list", "/api/session/:sessionID/workflow/definition", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Definition) }),
      error: SessionNotFoundError,
    }).annotateMerge(
      docs("workflow.definition.list", "List workflows", "Built-in, global and project workflows visible to a session."),
    ),
  )
  .add(
    HttpApiEndpoint.get("workflow.list", "/api/session/:sessionID/workflow", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Run) }),
      error: SessionNotFoundError,
    }).annotateMerge(docs("workflow.list", "List workflow runs", "Recent workflow runs a session owns.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.start", "/api/session/:sessionID/workflow", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        workflow: Schema.String,
        input: Schema.optional(Schema.String),
        script: Schema.optional(Schema.String),
        path: Schema.optional(Schema.String),
      }),
      success: Workflow.Run,
      error: [SessionNotFoundError, InvalidRequestError],
    }).annotateMerge(
      docs(
        "workflow.start",
        "Start workflow",
        "Start a workflow run owned by a session, by name or from a dynamic script or script path.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("workflow.interrupt", "/api/session/:sessionID/workflow/interrupt", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Run) }),
    }).annotateMerge(
      docs("workflow.interrupt", "Interrupt workflows", "Pause every running workflow a session owns, as Esc does."),
    ),
  )
  .add(
    HttpApiEndpoint.get("workflow.get", "/api/workflow/:runID", {
      params: RunParams,
      success: Workflow.Detail,
      error: WorkflowRunNotFoundError,
    }).annotateMerge(docs("workflow.get", "Get workflow run", "A run with its steps.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.pause", "/api/workflow/:runID/pause", {
      params: RunParams,
      success: Workflow.Run,
      error: RunErrors,
    }).annotateMerge(docs("workflow.pause", "Pause workflow", "Stop a run so it can resume later.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.resume", "/api/workflow/:runID/resume", {
      params: RunParams,
      success: Workflow.Run,
      error: RunErrors,
    }).annotateMerge(docs("workflow.resume", "Resume workflow", "Continue a paused run, replaying finished steps.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.retry", "/api/workflow/:runID/retry", {
      params: RunParams,
      success: Workflow.Run,
      error: RunErrors,
    }).annotateMerge(docs("workflow.retry", "Retry workflow", "Run a failed run again from its failed step.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.cancel", "/api/workflow/:runID/cancel", {
      params: RunParams,
      success: Workflow.Run,
      error: RunErrors,
    }).annotateMerge(docs("workflow.cancel", "Cancel workflow", "Cancel a run for good.")),
  )
  .add(
    HttpApiEndpoint.post("workflow.save", "/api/workflow/:runID/save", {
      params: RunParams,
      payload: Schema.Struct({
        name: Schema.optional(Schema.String),
        scope: Schema.optional(Schema.Literals(["project", "global"])),
      }),
      success: Workflow.Definition,
      error: RunErrors,
    }).annotateMerge(
      docs(
        "workflow.save",
        "Save workflow",
        "Copy a run's script into the project or global workflows directory so it can be run by name.",
      ),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "workflow", description: "Code-first workflow runs." }))

export const TeamGroup = HttpApiGroup.make("server.team")
  .add(
    HttpApiEndpoint.get("team.get", "/api/session/:sessionID/team", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.NullOr(Team.Info) }),
      error: UnknownError,
    }).annotateMerge(docs("team.get", "Get team", "The team a session leads or belongs to.")),
  )
  .annotateMerge(OpenApi.annotations({ title: "team", description: "Lead sessions and their named teammates." }))
