import { Channel } from "@plasma/core/channel"
import { Generate } from "@plasma/core/generate"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { AbsolutePath } from "@plasma/core/schema"
import { Mailbox } from "@plasma/core/mailbox"
import { Session } from "@plasma/core/session"
import { Task } from "@plasma/core/task"
import { TaskRunner } from "@plasma/core/task/runner"
import { Team } from "@plasma/core/team"
import { Workflow } from "@plasma/core/workflow"
import { ConflictError, InvalidRequestError, ServiceUnavailableError } from "@plasma/protocol/errors"
import {
  ChannelNotFoundError,
  TaskNotFoundError,
  WorkflowRunNotFoundError,
} from "@plasma/protocol/groups/orchestration"
import { WorkflowDesign } from "@plasma/core/workflow/design"
import { Global } from "@plasma/util/global"
import { Effect } from "effect"
import { HttpApiBuilder, HttpApiSchema } from "effect/unstable/httpapi"
import { Api } from "../api"
import { missingSession } from "./session-error"

const missingTask = (error: Task.NotFoundError) =>
  new TaskNotFoundError({ taskID: error.id, message: `Task not found: ${error.id}` })

const missingRun = (error: Workflow.NotFoundError) =>
  new WorkflowRunNotFoundError({ runID: error.id, message: `Workflow run not found: ${error.id}` })

const runErrors = <A, R>(
  effect: Effect.Effect<A, Workflow.NotFoundError | Workflow.StateError | Workflow.StartError, R>,
) =>
  effect.pipe(
    Effect.catchTag("Workflow.NotFoundError", (error) => Effect.fail(missingRun(error))),
    Effect.catchTag("Workflow.StateError", (error) => Effect.fail(new ConflictError({ message: error.message }))),
    Effect.catchTag("Workflow.StartError", (error) => Effect.fail(new InvalidRequestError({ message: error.message }))),
  )

const channelErrors = <A, R>(effect: Effect.Effect<A, Channel.NotFoundError | Channel.RejectedError, R>) =>
  effect.pipe(
    Effect.catchTag("Channel.NotFoundError", (error) =>
      Effect.fail(new ChannelNotFoundError({ channel: error.channel, message: `Channel not found: ${error.channel}` })),
    ),
    Effect.catchTag("Channel.RejectedError", (error) =>
      Effect.fail(new InvalidRequestError({ message: error.message })),
    ),
  )

export const TaskHandler = HttpApiBuilder.group(Api, "server.task", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const tasks = yield* Task.Service
    const workflows = yield* Workflow.Service
    const locations = yield* LocationServiceMap.Service
    return handlers
      .handle("task.list", (ctx) =>
        sessions.get(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.andThen(tasks.list({ rootID: ctx.params.sessionID, limit: 200 })),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("task.get", (ctx) => tasks.get(ctx.params.taskID).pipe(Effect.mapError(missingTask)))
      .handle("task.cancel", (ctx) =>
        Effect.gen(function* () {
          const task = yield* tasks.get(ctx.params.taskID).pipe(Effect.mapError(missingTask))
          if (Task.terminal(task.status)) return task
          const session = task.sessionID ? yield* sessions.get(task.sessionID).pipe(Effect.option) : undefined
          if (session?._tag === "Some")
            yield* TaskRunner.Service.use((runner) => runner.cancel(session.value.id)).pipe(
              Effect.provide(locations.get(session.value.location)),
              Effect.ignore,
            )
          return yield* tasks
            .fail(task.id, { error: "Cancelled by the user", status: "cancelled" })
            .pipe(Effect.mapError(missingTask))
        }),
      )
      .handle("task.restart", (ctx) =>
        Effect.gen(function* () {
          const task = yield* tasks.get(ctx.params.taskID).pipe(Effect.mapError(missingTask))
          if (Task.terminal(task.status))
            return yield* new ConflictError({ message: `Task ${task.id} is already ${task.status}` })
          if (task.workflow)
            return yield* workflows.restartTask(task.id).pipe(
              Effect.catchTag("Workflow.StateError", (error) =>
                Effect.fail(new ConflictError({ message: error.message })),
              ),
              Effect.catchTag("TaskRunner.RestartError", (error) =>
                Effect.fail(new ConflictError({ message: error.message })),
              ),
              Effect.catchTag("Task.NotFoundError", (error) => Effect.fail(missingTask(error))),
            )
          const parent = yield* sessions.get(task.parentID).pipe(Effect.option)
          if (parent._tag === "None")
            return yield* new ConflictError({ message: `Task ${task.id}'s parent Session is gone` })
          return yield* TaskRunner.Service.use((runner) => runner.restart(task.id)).pipe(
            Effect.provide(locations.get(parent.value.location)),
            Effect.catchTag("TaskRunner.RestartError", (error) =>
              Effect.fail(new ConflictError({ message: error.message })),
            ),
            Effect.catchTag("Task.NotFoundError", (error) => Effect.fail(missingTask(error))),
          )
        }),
      )
  }),
)

export const MailboxHandler = HttpApiBuilder.group(Api, "server.mailbox", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const mailbox = yield* Mailbox.Service
    const teams = yield* Team.Service
    // Teammates by name, the team lead as "lead", other sessions by title or a short ID.
    const names = Effect.fnUntraced(function* (tree: Mailbox.Tree) {
      const team = yield* teams.forSession(tree.rootID)
      const entries = yield* Effect.forEach(tree.sessions, (id) =>
        sessions.get(id).pipe(
          Effect.map((info) => info.title),
          Effect.orElseSucceed(() => undefined),
          Effect.map((title) => {
            const member = team?.members.find((item) => item.sessionID === id)
            if (member) return [id, member.name] as const
            if (team?.leadSessionID === id) return [id, "lead"] as const
            return [id, title || id.slice(-6)] as const
          }),
        ),
      )
      return Object.fromEntries(entries)
    })
    return handlers
      .handle("mailbox.tree", (ctx) =>
        sessions.get(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.andThen(mailbox.tree(ctx.params.sessionID)),
          Effect.flatMap((tree) => names(tree).pipe(Effect.map((map) => ({ data: tree.data, names: map })))),
        ),
      )
      .handle("mailbox.list", (ctx) =>
        sessions.get(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.andThen(mailbox.list({ to: ctx.params.sessionID, unread: ctx.query.unread === "true" })),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("mailbox.send", (ctx) =>
        mailbox
          .send({
            from: "user",
            to: ctx.params.sessionID,
            text: ctx.payload.text,
            ...(ctx.payload.kind ? { kind: ctx.payload.kind } : {}),
            ...(ctx.payload.replyTo ? { replyTo: ctx.payload.replyTo } : {}),
          })
          .pipe(
            Effect.mapError((error) =>
              error._tag === "Session.NativeExecutionRequiredError"
                ? new InvalidRequestError({
                    kind: "native_session_required",
                    message: `This operation is available only to native sessions: ${error.sessionID}`,
                  })
                : missingSession(error),
            ),
          ),
      )
  }),
)

export const ChannelHandler = HttpApiBuilder.group(Api, "server.channel", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const channels = yield* Channel.Service
    const session = (sessionID: Session.ID) => sessions.get(sessionID).pipe(Effect.mapError(missingSession))
    return handlers
      .handle("channel.list", (ctx) =>
        session(ctx.params.sessionID).pipe(
          Effect.andThen(channels.list({ sessionID: ctx.params.sessionID, user: true })),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("channel.create", (ctx) =>
        session(ctx.params.sessionID).pipe(
          Effect.andThen(
            channelErrors(
              channels.create({
                sessionID: ctx.params.sessionID,
                user: true,
                name: ctx.payload.name,
                ...(ctx.payload.topic ? { topic: ctx.payload.topic } : {}),
                ...(ctx.payload.members ? { members: ctx.payload.members } : {}),
              }),
            ),
          ),
        ),
      )
      .handle("channel.read", (ctx) =>
        session(ctx.params.sessionID).pipe(
          Effect.andThen(
            channelErrors(
              channels.read({
                sessionID: ctx.params.sessionID,
                user: true,
                channelID: ctx.params.channelID,
                ...(ctx.query.since !== undefined ? { since: ctx.query.since } : {}),
                ...(ctx.query.last !== undefined ? { last: ctx.query.last } : {}),
                ...(ctx.query.thread ? { thread: ctx.query.thread } : {}),
              }),
            ),
          ),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("channel.post", (ctx) =>
        session(ctx.params.sessionID).pipe(
          Effect.andThen(
            channelErrors(
              channels.post({
                sessionID: ctx.params.sessionID,
                user: true,
                channelID: ctx.params.channelID,
                ...(ctx.payload.id ? { id: ctx.payload.id } : {}),
                text: ctx.payload.text,
                ...(ctx.payload.replyTo ? { replyTo: ctx.payload.replyTo } : {}),
              }),
            ),
          ),
          Effect.map((res) => ({ post: res.post, pushed: res.pushed.length })),
        ),
      )
      .handle("channel.members", (ctx) =>
        channelErrors(channels.members(ctx.params.channelID)).pipe(Effect.map((data) => ({ data }))),
      )
      .handle("channel.delete", (ctx) =>
        channelErrors(channels.remove(ctx.params.channelID)).pipe(Effect.as(HttpApiSchema.NoContent.make())),
      )
  }),
)

export const WorkflowHandler = HttpApiBuilder.group(Api, "server.workflow", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const workflows = yield* Workflow.Service
    const global = yield* Global.Service
    const locations = yield* LocationServiceMap.Service
    const services = locations.get(Location.Ref.make({ directory: AbsolutePath.make(global.config) }))
    return handlers
      .handle("workflow.definition.list", (ctx) =>
        workflows.definitions(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("workflow.definition.source", (ctx) =>
        workflows.source(ctx.params.sessionID, ctx.params.workflow).pipe(
          Effect.catchTag("Session.NotFoundError", (error) => Effect.fail(missingSession(error))),
          Effect.catchTag("Workflow.StartError", (error) =>
            Effect.fail(new InvalidRequestError({ message: error.message })),
          ),
        ),
      )
      .handle("workflow.list", (ctx) =>
        sessions.get(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.andThen(workflows.list({ sessionID: ctx.params.sessionID, limit: 20 })),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("workflow.recent", (ctx) =>
        workflows
          .list({
            ...(ctx.query.sessionID ? { sessionID: ctx.query.sessionID } : {}),
            limit: ctx.query.limit ?? 20,
          })
          .pipe(Effect.map((data) => ({ data }))),
      )
      .handle("workflow.start", (ctx) =>
        workflows
          .start({
            sessionID: ctx.params.sessionID,
            workflow: ctx.payload.workflow,
            input: ctx.payload.input,
            script: ctx.payload.script,
            path: ctx.payload.path,
            digest: ctx.payload.digest,
          })
          .pipe(
            Effect.catchTag("Session.NotFoundError", (error) => Effect.fail(missingSession(error))),
            Effect.catchTag("Workflow.StartError", (error) =>
              Effect.fail(new InvalidRequestError({ message: error.message })),
            ),
          ),
      )
      .handle("workflow.design.list", (ctx) =>
        workflows.designs(ctx.params.sessionID).pipe(
          Effect.mapError(missingSession),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("workflow.design.save", (ctx) =>
        workflows
          .saveDesign({
            sessionID: ctx.params.sessionID,
            design: ctx.payload.design,
            scope: ctx.payload.scope ?? "project",
            ...(ctx.payload.expectedRevision !== undefined ? { expectedRevision: ctx.payload.expectedRevision } : {}),
          })
          .pipe(
            Effect.catchTag("Session.NotFoundError", (error) => Effect.fail(missingSession(error))),
            Effect.catchTag("Workflow.StartError", (error) =>
              Effect.fail(new InvalidRequestError({ message: error.message })),
            ),
            Effect.catchTag("Workflow.StateError", (error) =>
              Effect.fail(new ConflictError({ message: error.message })),
            ),
          ),
      )
      .handle(
        "workflow.design.revise",
        Effect.fn("server.workflow.design.revise")(function* (ctx) {
          const saved = yield* workflows.designs(ctx.params.sessionID).pipe(Effect.mapError(missingSession))
          const current = ctx.payload.design ?? saved.find((item) => item.name === ctx.payload.name)
          const generate = yield* Generate.Service
          const text = yield* generate
            .text({ prompt: WorkflowDesign.revisePrompt(current, ctx.payload.instruction) })
            .pipe(
              Effect.mapError((error) =>
                error._tag === "Generate.ModelSelectionError"
                  ? new InvalidRequestError({ message: error.message })
                  : new ServiceUnavailableError({ message: error.message, service: error.service }),
              ),
            )
          const parsed = WorkflowDesign.parseRevision(text, {
            revision: current?.revision ?? 0,
            ...(current?.source ? { source: current.source } : {}),
          })
          if (!parsed.ok) return yield* new InvalidRequestError({ message: parsed.message })
          return parsed.design
        }, Effect.provide(services)),
      )
      .handle("workflow.interrupt", (ctx) =>
        workflows.interrupt(ctx.params.sessionID).pipe(Effect.map((data) => ({ data }))),
      )
      .handle("workflow.get", (ctx) => workflows.get(ctx.params.runID).pipe(Effect.mapError(missingRun)))
      .handle("workflow.pause", (ctx) => runErrors(workflows.pause(ctx.params.runID)))
      .handle("workflow.resume", (ctx) => runErrors(workflows.resume(ctx.params.runID)))
      .handle("workflow.retry", (ctx) => runErrors(workflows.retry(ctx.params.runID)))
      .handle("workflow.cancel", (ctx) => runErrors(workflows.cancel(ctx.params.runID)))
      .handle("workflow.skip", (ctx) => runErrors(workflows.skip(ctx.params.runID, ctx.params.stepID)))
      .handle("workflow.save", (ctx) =>
        runErrors(
          workflows.save({
            runID: ctx.params.runID,
            ...(ctx.payload.name ? { name: ctx.payload.name } : {}),
            scope: ctx.payload.scope ?? "project",
            ...(ctx.payload.overwrite ? { overwrite: true } : {}),
          }),
        ),
      )
  }),
)

export const TeamHandler = HttpApiBuilder.group(Api, "server.team", (handlers) =>
  Effect.gen(function* () {
    const teams = yield* Team.Service
    return handlers.handle("team.get", (ctx) =>
      teams.forSession(ctx.params.sessionID).pipe(Effect.map((data) => ({ data: data ?? null }))),
    )
  }),
)
