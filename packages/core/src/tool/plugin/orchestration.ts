export * as OrchestrationTools from "./orchestration.js"

import { ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import { fromMetadata } from "@supercode/schema/session-goal"
import { Effect, Schema } from "effect"
import { Mailbox } from "../../mailbox.js"
import { Permission } from "../../permission.js"
import { Session } from "../../session.js"
import { SessionSchema } from "../../session/schema.js"
import { Task } from "../../task.js"
import { TaskRunner } from "../../task/runner.js"
import { Team } from "../../team.js"

const MessageInput = Schema.Struct({
  action: Schema.Literals(["send", "read"]),
  to: Schema.optionalKey(Schema.String).annotate({
    description: 'send: a sessionID, a teammate name, "lead" for your team lead, or "parent" for the session that started you.',
  }),
  text: Schema.optionalKey(Schema.String).annotate({ description: "send: the message." }),
  kind: Schema.optionalKey(Schema.Literals(["message", "request", "result"])).annotate({
    description: 'send: "request" when you expect an answer, "result" when you answer one.',
  }),
  reply_to: Schema.optionalKey(Schema.String).annotate({ description: "send: the message ID a result answers." }),
  all: Schema.optionalKey(Schema.Boolean).annotate({ description: "read: include messages already read." }),
})

const TaskListInput = Schema.Struct({
  action: Schema.Literals(["list", "create", "claim", "assign", "complete", "fail", "wait", "resume"]),
  id: Schema.optionalKey(Schema.String).annotate({ description: "The task, for every action but list and create." }),
  title: Schema.optionalKey(Schema.String).annotate({ description: "create: a short title." }),
  description: Schema.optionalKey(Schema.String),
  dependencies: Schema.optionalKey(Schema.Array(Schema.String)).annotate({
    description: "create: task IDs that must complete before this one becomes ready.",
  }),
  owner: Schema.optionalKey(Schema.String).annotate({ description: "create/assign: a teammate name." }),
  result: Schema.optionalKey(Schema.String).annotate({ description: "complete: what was done." }),
  error: Schema.optionalKey(Schema.String).annotate({ description: "fail: why." }),
})

const TeamSpawnInput = Schema.Struct({
  name: Schema.String.annotate({ description: "A short unique teammate name, like reviewer or tests." }),
  agent: Schema.String.annotate({ description: "The subagent type the teammate runs as." }),
  prompt: Schema.String.annotate({ description: "The teammate's standing assignment, with all context it needs." }),
  model: Schema.optionalKey(Schema.String),
})

const EvidenceInput = Schema.Struct({
  criterion: Schema.String.annotate({ description: "An acceptance criterion of the session goal, verbatim." }),
  status: Schema.Literals(["met", "unmet"]),
  evidence: Schema.String.annotate({ description: "What shows it: tests, files, command output." }),
})

const describe = (task: Task.Info) =>
  [
    `${task.id} [${task.status}] ${task.title}`,
    task.owner ? `owner=${task.owner}` : undefined,
    task.dependencies.length ? `after=${task.dependencies.join(",")}` : undefined,
    task.sessionID ? `session=${task.sessionID}` : undefined,
  ]
    .filter(Boolean)
    .join(" ")

export const Plugin = {
  id: "supercode.tool.orchestration",
  effect: Effect.fn("OrchestrationTools.Plugin")(function* (ctx: Context) {
    const sessions = yield* Session.Service
    const mailbox = yield* Mailbox.Service
    const tasks = yield* Task.Service
    const teams = yield* Team.Service
    const runner = yield* TaskRunner.Service
    const permission = yield* Permission.Service

    const root = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
      let current = yield* sessions.get(sessionID)
      while (current.parentID) current = yield* sessions.get(current.parentID)
      return current
    })

    // Team members and their lead share the team's list; other Sessions share their root Session's list.
    const scope = Effect.fnUntraced(function* (sessionID: SessionSchema.ID) {
      const team = yield* teams.forSession(sessionID)
      const self = team?.members.find((member) => member.sessionID === sessionID)
      if (team) return { team, owner: self?.name ?? "lead", parentID: team.leadSessionID }
      const top = yield* root(sessionID)
      return { team: undefined, owner: sessionID === top.id ? "lead" : sessionID, parentID: top.id }
    })

    const resolve = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, to: string) {
      const session = yield* sessions.get(sessionID)
      if (to === "parent") {
        if (!session.parentID) return yield* new ToolFailure({ message: "This session has no parent" })
        return session.parentID
      }
      const team = yield* teams.forSession(sessionID)
      if (to === "lead" && team) return team.leadSessionID
      const member = team?.members.find((item) => item.name === to)
      if (member) return member.sessionID
      if (!Schema.is(SessionSchema.ID)(to))
        return yield* new ToolFailure({ message: `Unknown recipient "${to}". Use a sessionID, a teammate name, "lead" or "parent".` })
      yield* sessions.get(to).pipe(Effect.mapError(() => new ToolFailure({ message: `Session not found: ${to}` })))
      return to
    })

    const failure = (error: unknown) =>
      new ToolFailure({ message: error instanceof Error ? error.message : String(error), error })

    yield* ctx.tool
      .transform((editor) => {
        editor.add({
          name: "message",
          options: { codemode: false },
          description: [
            "Durable messages between sessions: a teammate, your team lead, your parent, or any session by ID.",
            "send: the server stores the message and delivers it to the recipient's next turn; it survives restarts.",
            "read: lists messages sent to you and marks them read.",
            "Messages coordinate work. Do not wait on them: continue your own work after sending.",
          ].join("\n"),
          input: MessageInput,
          output: Schema.Struct({ count: Schema.Number }),
          execute: (input, context) =>
            Effect.gen(function* () {
              if (input.action === "read") {
                const messages = yield* mailbox.list({ to: context.sessionID, unread: input.all !== true })
                yield* Effect.forEach(messages, (item) => mailbox.markRead(item.id).pipe(Effect.ignore), {
                  discard: true,
                })
                return {
                  output: { count: messages.length },
                  content: messages.length ? messages.map((item) => Mailbox.envelope(item)).join("\n\n") : "No messages.",
                }
              }
              if (!input.to || !input.text) return yield* new ToolFailure({ message: "send needs to and text" })
              const to = yield* resolve(context.sessionID, input.to)
              const sent = yield* mailbox.send({
                from: context.sessionID,
                to,
                kind: input.kind ?? "message",
                text: input.text,
                ...(input.reply_to ? { replyTo: Mailbox.ID.make(input.reply_to) } : {}),
              })
              return { output: { count: 1 }, content: `Message ${sent.id} sent to ${to}.` }
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })

        editor.add({
          name: "tasklist",
          options: { codemode: false },
          description: [
            "The shared task list of your team, or of your session tree when you are not on a team.",
            "list shows status, owner, dependencies and the session working on each task; create adds one (blocked until its dependencies complete);",
            "claim takes a ready task for yourself; assign gives it to a teammate; complete and fail finish it; wait and resume mark you blocked on someone.",
          ].join("\n"),
          input: TaskListInput,
          output: Schema.Struct({ count: Schema.Number }),
          execute: (input, context) =>
            Effect.gen(function* () {
              const found = yield* scope(context.sessionID)
              if (input.action === "list") {
                const list = found.team
                  ? yield* tasks.list({ teamID: found.team.id })
                  : yield* tasks.list({ parentID: found.parentID })
                return {
                  output: { count: list.length },
                  content: list.length ? list.map(describe).join("\n") : "The task list is empty.",
                }
              }
              if (input.action === "create") {
                if (!input.title) return yield* new ToolFailure({ message: "create needs a title" })
                const task = yield* tasks.create({
                  title: input.title,
                  ...(input.description ? { description: input.description } : {}),
                  parentID: found.parentID,
                  dependencies: (input.dependencies ?? []).map((id) => Task.ID.make(id)),
                  ...(input.owner ? { owner: input.owner } : {}),
                  ...(found.team ? { teamID: found.team.id } : {}),
                })
                return { output: { count: 1 }, content: describe(task) }
              }
              if (!input.id) return yield* new ToolFailure({ message: `${input.action} needs the task id` })
              const id = Task.ID.make(input.id)
              const task =
                input.action === "claim"
                  ? yield* tasks.claim(id, found.owner, context.sessionID)
                  : input.action === "assign"
                    ? yield* tasks.assign(id, input.owner ?? found.owner)
                    : input.action === "complete"
                      ? yield* tasks.complete(id, input.result ?? "")
                      : input.action === "fail"
                        ? yield* tasks.fail(id, { error: input.error ?? "Failed" })
                        : yield* tasks.waiting(id, input.action === "wait")
              return { output: { count: 1 }, content: describe(task) }
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })

        editor.add({
          name: "team_spawn",
          options: { codemode: false, permission: "team" },
          description: [
            "Adds a named teammate to your team: a background session that works on its assignment and shares the team's task list and messages.",
            "Only use this when the user explicitly asks for a team or teammates. For one-off work use the subagent tool.",
          ].join("\n"),
          input: TeamSpawnInput,
          output: Schema.Struct({ sessionID: Schema.String, taskID: Schema.String, team: Schema.String }),
          execute: (input, context) =>
            Effect.gen(function* () {
              const session = yield* sessions.get(context.sessionID)
              if (session.parentID)
                return yield* new ToolFailure({ message: "Only a top-level session can lead a team." })
              yield* permission
                .assert({
                  action: "team",
                  resources: [input.name],
                  sessionID: context.sessionID,
                  agent: context.agent,
                  source: { type: "tool", messageID: context.messageID, id: context.id },
                })
                .pipe(Effect.mapError((error) => new ToolFailure({ message: "Team creation denied", error })))
              const team = yield* teams.ensure(context.sessionID)
              if (team.members.some((member) => member.name === input.name))
                return yield* new ToolFailure({ message: `Teammate "${input.name}" already exists; message it instead.` })
              const launched = yield* runner.launch({
                parentID: context.sessionID,
                title: input.name,
                agent: input.agent,
                ...(input.model ? { model: input.model } : {}),
                background: true,
                teamID: team.id,
                owner: input.name,
                prompt: [
                  `You are "${input.name}", a teammate on a team led by session ${context.sessionID}.`,
                  "Use the tasklist tool for the shared task list, and the message tool to reach the lead or teammates by name.",
                  "",
                  input.prompt,
                ].join("\n"),
              })
              yield* teams.addMember(team.id, { name: input.name, sessionID: launched.sessionID, agent: input.agent })
              yield* runner.background(launched)
              return {
                output: { sessionID: launched.sessionID, taskID: launched.task.id, team: team.id },
                content: `Teammate "${input.name}" is working in the background (sessionID: ${launched.sessionID}). You will be notified when it finishes; message it by name.`,
              }
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })

        editor.add({
          name: "goal_evidence",
          options: { codemode: false },
          description:
            "Records whether an acceptance criterion of the session goal is met, with evidence. It never completes the goal; the user does.",
          input: EvidenceInput,
          output: Schema.Struct({ criterion: Schema.String, status: Schema.String }),
          execute: (input, context) =>
            Effect.gen(function* () {
              const top = yield* root(context.sessionID)
              const goal = fromMetadata(top.metadata)
              if (!goal) return yield* new ToolFailure({ message: "The session has no goal." })
              if (!goal.acceptance?.includes(input.criterion))
                return yield* new ToolFailure({
                  message: `Not an acceptance criterion of the goal. Criteria: ${(goal.acceptance ?? []).join(" | ") || "none"}`,
                })
              yield* sessions.setMetadata({
                sessionID: top.id,
                metadata: {
                  ...top.metadata,
                  goal: {
                    ...goal,
                    evidence: {
                      ...goal.evidence,
                      [input.criterion]: {
                        status: input.status,
                        evidence: input.evidence,
                        source: context.sessionID,
                        time: Date.now(),
                      },
                    },
                  },
                },
              })
              return {
                output: { criterion: input.criterion, status: input.status },
                content: `Recorded: "${input.criterion}" is ${input.status}.`,
              }
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })
      })
      .pipe(Effect.orDie)

    // Tools that only apply to some sessions stay out of the others' requests.
    yield* ctx.session.hook("context", (event) =>
      Effect.gen(function* () {
        if (!event.tools.goal_evidence && !event.tools.team_spawn) return
        const session = yield* sessions.get(event.sessionID)
        if (session.parentID) delete event.tools.team_spawn
        const top = session.parentID ? yield* root(session.id) : session
        const goal = fromMetadata(top.metadata)
        if (goal?.status !== "active" || !goal.acceptance?.length) delete event.tools.goal_evidence
      }).pipe(Effect.catch(() => Effect.void)),
    )
  }),
}
