import { Channel } from "@plasma/schema/channel"
import { Mailbox } from "@plasma/schema/mailbox"
import { Session } from "@plasma/schema/session"
import { Task } from "@plasma/schema/task"
import { Team } from "@plasma/schema/team"
import { NonNegativeInt, PositiveInt } from "@plasma/schema/schema"
import { Workflow } from "@plasma/schema/workflow"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, HttpApiSchema, OpenApi } from "effect/unstable/httpapi"
import {
  ConflictError,
  InvalidRequestError,
  ServiceUnavailableError,
  SessionNotFoundError,
  UnknownError,
} from "../errors.js"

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

export class ChannelNotFoundError extends Schema.TaggedError<ChannelNotFoundError>()(
  "ChannelNotFoundError",
  { channel: Schema.String, message: Schema.String },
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
    }).annotateMerge(
      docs("task.list", "List tasks", "Tasks a session started: subagents, workflow tasks and teammates."),
    ),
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
  .add(
    HttpApiEndpoint.post("task.restart", "/api/task/:taskID/restart", {
      params: { taskID: Task.ID },
      success: Task.Info,
      error: [TaskNotFoundError, ConflictError],
    }).annotateMerge(
      docs(
        "task.restart",
        "Restart task",
        "Cancel one task's attempt and start one new attempt in the same child Session, leaving sibling tasks running. A workflow task bumps its step attempt and the step keeps waiting. Settled tasks and tasks at the attempt limit conflict.",
      ),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({ title: "task", description: "Tasks subagents, workflows and teammates run as." }),
  )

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
    HttpApiEndpoint.get("mailbox.tree", "/api/session/:sessionID/mailbox/tree", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({
        data: Schema.Array(Mailbox.Info),
        names: Schema.Record(Schema.String, Schema.String),
      }),
      error: SessionNotFoundError,
    }).annotateMerge(
      docs(
        "mailbox.tree",
        "List tree messages",
        "The newest messages sent to any session in a session's tree, oldest first, with display names for its sessions.",
      ),
    ),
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
      error: [InvalidRequestError, SessionNotFoundError],
    }).annotateMerge(docs("mailbox.send", "Send message", "Send a durable message to a session from the user.")),
  )
  .annotateMerge(OpenApi.annotations({ title: "mailbox", description: "Durable messages between sessions." }))

const ChannelParams = { sessionID: Session.ID, channelID: Channel.ID }
const ChannelErrors = [SessionNotFoundError, ChannelNotFoundError, InvalidRequestError]

export const ChannelGroup = HttpApiGroup.make("server.channel")
  .add(
    HttpApiEndpoint.get("channel.list", "/api/session/:sessionID/channel", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Channel.Summary) }),
      error: SessionNotFoundError,
    }).annotateMerge(
      docs("channel.list", "List channels", "Channels in a session's tree, with the user's unread counts."),
    ),
  )
  .add(
    HttpApiEndpoint.post("channel.create", "/api/session/:sessionID/channel", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        name: Schema.String,
        topic: Schema.optional(Schema.String),
        members: Schema.optional(Schema.Array(Session.ID)),
      }),
      success: Channel.Info,
      error: ChannelErrors,
    }).annotateMerge(docs("channel.create", "Create channel", "Create a channel in a session's tree as the user.")),
  )
  .add(
    HttpApiEndpoint.get("channel.read", "/api/session/:sessionID/channel/:channelID/post", {
      params: ChannelParams,
      query: Schema.Struct({
        since: Schema.NumberFromString.pipe(Schema.decodeTo(NonNegativeInt), Schema.optional),
        last: Schema.NumberFromString.pipe(Schema.decodeTo(PositiveInt), Schema.optional),
        thread: Schema.optional(Channel.PostID),
      }),
      success: Schema.Struct({ data: Schema.Array(Channel.Post) }),
      error: ChannelErrors,
    }).annotateMerge(
      docs(
        "channel.read",
        "Read channel",
        "Posts after the user's read cursor, or since, last or a thread; advances the cursor.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("channel.post", "/api/session/:sessionID/channel/:channelID/post", {
      params: ChannelParams,
      payload: Schema.Struct({
        id: Schema.optional(Channel.PostID),
        text: Schema.String,
        replyTo: Schema.optional(Channel.PostID),
      }),
      success: Schema.Struct({ post: Channel.Post, pushed: Schema.Finite }),
      error: ChannelErrors,
    }).annotateMerge(
      docs(
        "channel.post",
        "Post to channel",
        "Post to a channel as the user; @name and @channel notify. A repeated post id with the same content returns the original post.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.get("channel.members", "/api/session/:sessionID/channel/:channelID/member", {
      params: ChannelParams,
      success: Schema.Struct({ data: Schema.Array(Session.ID) }),
      error: ChannelErrors,
    }).annotateMerge(docs("channel.members", "List channel members", "Sessions that belong to a channel.")),
  )
  .add(
    HttpApiEndpoint.delete("channel.delete", "/api/session/:sessionID/channel/:channelID", {
      params: ChannelParams,
      success: HttpApiSchema.NoContent,
      error: ChannelErrors,
    }).annotateMerge(docs("channel.delete", "Delete channel", "Remove a channel and its posts from the session tree.")),
  )
  .annotateMerge(OpenApi.annotations({ title: "channel", description: "Shared post logs inside one session tree." }))

export const WorkflowGroup = HttpApiGroup.make("server.workflow")
  .add(
    HttpApiEndpoint.get("workflow.definition.list", "/api/session/:sessionID/workflow/definition", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Definition) }),
      error: SessionNotFoundError,
    }).annotateMerge(
      docs(
        "workflow.definition.list",
        "List workflows",
        "Built-in, global and project workflows visible to a session.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.get("workflow.definition.source", "/api/session/:sessionID/workflow/definition/:workflow/source", {
      params: { sessionID: Session.ID, workflow: Schema.String },
      success: Schema.Struct({
        script: Schema.String,
        digest: Schema.String.annotate({ description: "SHA-256 of the script file's bytes, as lowercase hex." }),
      }),
      error: [SessionNotFoundError, InvalidRequestError],
    }).annotateMerge(
      docs(
        "workflow.definition.source",
        "Read workflow script",
        "The script a named global or project workflow runs, read by the server, with its SHA-256 for launch consent. A built-in workflow has no script.",
      ),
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
    HttpApiEndpoint.get("workflow.recent", "/api/workflow", {
      query: Schema.Struct({
        sessionID: Schema.optional(Session.ID).annotate({
          description: "Only runs this session owns. When omitted, returns runs across sessions.",
        }),
        limit: Schema.optional(
          Schema.NumberFromString.check(
            Schema.isInt(),
            Schema.isGreaterThanOrEqualTo(1),
            Schema.isLessThanOrEqualTo(100),
          ),
        ).annotate({ description: "Maximum number of runs to return, newest first. Defaults to 20." }),
      }),
      success: Schema.Struct({ data: Schema.Array(Workflow.Run) }),
    }).annotateMerge(
      docs(
        "workflow.recent",
        "List recent workflow runs",
        "Recent workflow runs across sessions, newest first, optionally for one session.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("workflow.start", "/api/session/:sessionID/workflow", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        workflow: Schema.String,
        input: Schema.optional(Schema.String),
        script: Schema.optional(Schema.String),
        path: Schema.optional(Schema.String),
        digest: Schema.optional(Schema.String).annotate({
          description:
            "SHA-256 of the named workflow's script that the caller approved. The start is refused when the file no longer has it.",
        }),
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
    HttpApiEndpoint.get("workflow.design.list", "/api/session/:sessionID/workflow/design", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Design) }),
      error: SessionNotFoundError,
    }).annotateMerge(
      docs(
        "workflow.design.list",
        "List workflow designs",
        "Saved role, task, dependency and review-gate designs visible to a session; each runs by name like any workflow.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.put("workflow.design.save", "/api/session/:sessionID/workflow/design", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        design: Workflow.Design,
        scope: Schema.optional(Schema.Literals(["project", "global"])),
        expectedRevision: Schema.optional(Schema.Finite),
      }),
      success: Workflow.Design,
      error: [SessionNotFoundError, InvalidRequestError, ConflictError],
    }).annotateMerge(
      docs(
        "workflow.design.save",
        "Save workflow design",
        "Validate and save a design as the next revision. Invalid dependencies, unknown roles or unbounded repair loops are rejected with the reasons; a stale expectedRevision conflicts. Saving never starts a run.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("workflow.design.revise", "/api/session/:sessionID/workflow/design/revise", {
      params: { sessionID: Session.ID },
      payload: Schema.Struct({
        instruction: Schema.String,
        design: Schema.optional(Workflow.Design),
        name: Schema.optional(Schema.String),
      }),
      success: Workflow.Design,
      error: [SessionNotFoundError, InvalidRequestError, ServiceUnavailableError],
    }).annotateMerge(
      docs(
        "workflow.design.revise",
        "Revise workflow design",
        "Ask the model to create or change a design from a natural-language instruction. The result is a validated proposal and is not saved; save it to make it the next revision.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("workflow.interrupt", "/api/session/:sessionID/workflow/interrupt", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Workflow.Run) }),
    }).annotateMerge(docs("workflow.interrupt", "Interrupt workflows", "Pause every running workflow a session owns.")),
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
    HttpApiEndpoint.post("workflow.skip", "/api/workflow/:runID/step/:stepID/skip", {
      params: { runID: Workflow.RunID, stepID: Schema.String },
      success: Workflow.Step,
      error: RunErrors,
    }).annotateMerge(
      docs(
        "workflow.skip",
        "Skip workflow agent",
        "Skip a queued or running agent of a running run; its agent() call resolves null.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("workflow.save", "/api/workflow/:runID/save", {
      params: RunParams,
      payload: Schema.Struct({
        name: Schema.optional(Schema.String),
        scope: Schema.optional(Schema.Literals(["project", "global"])),
        overwrite: Schema.optional(Schema.Boolean),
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
