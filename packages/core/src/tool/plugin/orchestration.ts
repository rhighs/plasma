export * as OrchestrationTools from "./orchestration.js"

import { ToolFailure } from "@supercode/ai"
import type { Context } from "@supercode/plugin/effect/plugin"
import { NonNegativeInt, PositiveInt } from "@supercode/schema/schema"
import { COMPLETE, criteria, fromMetadata, key, met } from "@supercode/schema/session-goal"
import type { Info } from "@supercode/schema/session-goal"
import { Effect, Schema } from "effect"
import { Channel } from "../../channel.js"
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
    description:
      'send: a sessionID, a teammate name, "lead" for your team lead, "parent" for the session that started you, or "#channel" to post to a channel.',
  }),
  text: Schema.optionalKey(Schema.String).annotate({ description: "send: the message." }),
  kind: Schema.optionalKey(Schema.Literals(["message", "request", "result"])).annotate({
    description: 'send: "request" when you expect an answer, "result" when you answer one.',
  }),
  reply_to: Schema.optionalKey(Schema.String).annotate({
    description: "send: the message ID a result answers, or the post ID a channel post replies to.",
  }),
  all: Schema.optionalKey(Schema.Boolean).annotate({ description: "read: include messages already read." }),
})

const ChannelInput = Schema.Struct({
  action: Schema.Literals(["list", "create", "join", "leave", "read", "topic", "notify"]),
  name: Schema.optionalKey(Schema.String).annotate({
    description: 'Every action but list: the channel, like "#team", "#tree" or a channel you created.',
  }),
  topic: Schema.optionalKey(Schema.String).annotate({
    description: "create/topic: one line on what the channel is for.",
  }),
  members: Schema.optionalKey(Schema.Array(Schema.String)).annotate({
    description: "create: teammate names or sessionIDs to add besides you.",
  }),
  since: Schema.optionalKey(NonNegativeInt).annotate({
    description: "read: posts after this seq; defaults to your unread.",
  }),
  last: Schema.optionalKey(PositiveInt).annotate({ description: "read: only the last N posts." }),
  thread: Schema.optionalKey(Schema.String).annotate({
    description: "read: a post ID; returns that post and its replies.",
  }),
  notify: Schema.optionalKey(Schema.Literals(["all", "mentions", "none"])).annotate({
    description: "notify: which posts reach you directly. mentions (default) is mentions and replies to you.",
  }),
})

const TaskListInput = Schema.Struct({
  action: Schema.Literals(["list", "create", "claim", "assign", "complete", "fail", "cancel", "wait", "resume"]),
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

const GoalInput = Schema.Struct({
  action: Schema.Literals(["get", "set", "accept", "pause", "resume", "clear", "evidence", "complete"]),
  text: Schema.optionalKey(Schema.String).annotate({ description: "set: the goal, specific and checkable." }),
  criteria: Schema.optionalKey(Schema.Array(Schema.String)).annotate({
    description: "set: acceptance criteria that define done.",
  }),
  criterion: Schema.optionalKey(Schema.String).annotate({
    description: "accept: a new acceptance criterion. evidence: an existing criterion, verbatim.",
  }),
  status: Schema.optionalKey(Schema.Literals(["met", "unmet"])).annotate({
    description: "evidence: whether it is met.",
  }),
  evidence: Schema.optionalKey(Schema.String).annotate({
    description: "evidence: what shows it, such as tests, files or command output.",
  }),
})

const goalMetadata = (metadata: SessionSchema.Metadata | undefined, goal: Info | undefined) => {
  const rest = Object.fromEntries(Object.entries(metadata ?? {}).filter(([k]) => k !== key))
  return goal ? { ...rest, [key]: goal } : rest
}

const describeGoal = (goal: Info) =>
  [
    `Goal [${goal.status}]: ${goal.text}`,
    ...criteria(goal).map(
      (item) =>
        `- ${item.text}: ${item.evidence ? `${item.evidence.status} (${item.evidence.evidence})` : "no evidence yet"}`,
    ),
  ].join("\n")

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
    const channels = yield* Channel.Service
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
        return yield* new ToolFailure({
          message: `Unknown recipient "${to}". Use a sessionID, a teammate name, "lead" or "parent".`,
        })
      yield* sessions.get(to).pipe(Effect.mapError(() => new ToolFailure({ message: `Session not found: ${to}` })))
      if ((yield* root(to)).id !== (yield* root(sessionID)).id)
        return yield* new ToolFailure({ message: `Session ${to} is outside your session tree` })
      return to
    })

    const failure = (error: unknown) => {
      if (error instanceof Channel.NotFoundError)
        return new ToolFailure({ message: `Channel not found: ${error.channel}` })
      if (error instanceof Channel.RejectedError) return new ToolFailure({ message: error.message })
      return new ToolFailure({ message: error instanceof Error ? error.message : String(error), error })
    }

    const postID = (raw: string) =>
      Schema.is(Channel.PostID)(raw)
        ? Effect.succeed(raw)
        : Effect.fail(new ToolFailure({ message: `Not a channel post ID: ${raw}` }))

    yield* ctx.tool
      .transform((editor) => {
        editor.add({
          name: "message",
          options: { codemode: false },
          description: [
            'Durable messages between sessions in your session tree: a teammate, your team lead, your parent, or any session by ID. A "#channel" recipient posts to that channel instead (see the channel tool).',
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
                  content: messages.length
                    ? messages.map((item) => Mailbox.envelope(item)).join("\n\n")
                    : "No messages.",
                }
              }
              if (!input.to || !input.text) return yield* new ToolFailure({ message: "send needs to and text" })
              if (input.to.startsWith("#")) {
                if (input.kind) return yield* new ToolFailure({ message: "kind is not supported for channel posts" })
                yield* permission
                  .assert({
                    action: "channel",
                    resources: [Channel.normalize(input.to)],
                    sessionID: context.sessionID,
                    agent: context.agent,
                    source: { type: "tool", messageID: context.messageID, id: context.id },
                  })
                  .pipe(Effect.mapError((error) => new ToolFailure({ message: "Channel post denied", error })))
                const scope = { sessionID: context.sessionID }
                const channel = yield* channels.resolve(scope, input.to)
                const replyTo = input.reply_to ? yield* postID(input.reply_to) : undefined
                const sent = yield* channels.post({
                  ...scope,
                  channelID: channel.id,
                  text: input.text,
                  ...(replyTo ? { replyTo } : {}),
                })
                return {
                  output: { count: 1 },
                  content: `Posted ${sent.post.id} to #${channel.name}${sent.pushed.length ? `; delivered directly to ${sent.pushed.length}` : ""}.`,
                }
              }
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
          name: "channel",
          options: { codemode: false, permission: "channel" },
          description: [
            "Channels are shared, durable logs where the sessions of your session tree talk: #team for your team, #tree for every session under your root session, and channels you create for a workstream. The user reads every channel.",
            'Post with the message tool and a "#channel" recipient. A plain post wakes nobody: members see an unread count and read when they choose. "@name" (a teammate, "lead", "parent" or a sessionID) and replies reach that session directly and wake it.',
            "list shows channels with unread counts; read returns your unread posts (or since, last, thread) and marks them read; create, join, leave, topic and notify manage channels.",
            "Write like a person in a group chat: one or two short sentences per post, no headings or bullet lists, and no acknowledgements or thanks — post only new information, decisions or questions.",
          ].join("\n"),
          input: ChannelInput,
          output: Schema.Struct({ count: Schema.Number }),
          execute: (input, context) =>
            Effect.gen(function* () {
              const scope = { sessionID: context.sessionID }
              if (input.action === "list") {
                const list = yield* channels.list(scope)
                return {
                  output: { count: list.length },
                  content: list
                    .map(
                      (item) =>
                        `#${item.channel.name} [${item.channel.rule}] unread ${item.unread}, mentions ${item.mentions}${item.channel.topic ? ` — ${Mailbox.escape(item.channel.topic)}` : ""}`,
                    )
                    .join("\n"),
                }
              }
              if (!input.name) return yield* new ToolFailure({ message: `${input.action} needs the channel name` })
              if (input.action === "create") {
                const members = yield* Effect.forEach(input.members ?? [], (to) => resolve(context.sessionID, to))
                yield* permission
                  .assert({
                    action: "channel",
                    resources: [Channel.normalize(input.name), ...members],
                    sessionID: context.sessionID,
                    agent: context.agent,
                    source: { type: "tool", messageID: context.messageID, id: context.id },
                  })
                  .pipe(Effect.mapError((error) => new ToolFailure({ message: "Channel creation denied", error })))
                const created = yield* channels.create({
                  ...scope,
                  name: input.name,
                  ...(input.topic ? { topic: input.topic } : {}),
                  members,
                })
                return { output: { count: 1 }, content: `Created #${created.name}.` }
              }
              const channel = yield* channels.resolve(scope, input.name)
              if (input.action === "read") {
                const thread = input.thread ? yield* postID(input.thread) : undefined
                const posts = yield* channels.read({
                  ...scope,
                  channelID: channel.id,
                  ...(input.since !== undefined ? { since: input.since } : {}),
                  ...(input.last !== undefined ? { last: input.last } : {}),
                  ...(thread ? { thread } : {}),
                })
                return {
                  output: { count: posts.length },
                  content: posts.length
                    ? posts.map((post) => Channel.envelope(channel, post)).join("\n\n")
                    : `No new posts in #${channel.name}.`,
                }
              }
              if (input.action === "join") yield* channels.join(context.sessionID, channel.id)
              if (input.action === "leave") yield* channels.leave(context.sessionID, channel.id)
              if (input.action === "topic") {
                if (!input.topic) return yield* new ToolFailure({ message: "topic requires a topic" })
                yield* channels.setTopic(scope, channel.id, input.topic)
              }
              if (input.action === "notify") {
                if (!input.notify) return yield* new ToolFailure({ message: "notify requires a notify setting" })
                yield* channels.setNotify(context.sessionID, channel.id, input.notify)
              }
              return { output: { count: 1 }, content: `#${channel.name}: ${input.action} done.` }
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })

        editor.add({
          name: "tasklist",
          options: { codemode: false },
          description: [
            "The shared task list of your team, or of your session tree when you are not on a team.",
            "list shows status, owner, dependencies and the session working on each task; create adds one (blocked until its dependencies complete);",
            "claim takes a ready task for yourself; assign gives it to a teammate; complete and fail finish it; cancel stops it and any session working on it; wait and resume mark you blocked on someone.",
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
              if (input.action === "cancel") {
                const cur = yield* tasks.get(id)
                if (Task.terminal(cur.status)) return { output: { count: 1 }, content: describe(cur) }
                if (cur.sessionID) yield* runner.cancel(cur.sessionID).pipe(Effect.ignore)
                const task = yield* tasks.fail(id, { error: input.error ?? "Cancelled", status: "cancelled" })
                return { output: { count: 1 }, content: describe(task) }
              }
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
            "Use a team for sustained parallel work split across roles that coordinate through the task list and messages. For one-off work use the subagent tool.",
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
                return yield* new ToolFailure({
                  message: `Teammate "${input.name}" already exists; message it instead.`,
                })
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
          name: "goal",
          options: { codemode: false },
          description: [
            "The session goal: what the session works toward across turns, with acceptance criteria that define done.",
            "get: text, status, criteria and recorded evidence. set: a new active goal (replaces the current one). accept: adds an acceptance criterion.",
            "pause, resume and clear change the goal; evidence records whether a criterion is met, with proof. complete requires met evidence for every criterion.",
            `Record met evidence for every criterion, then report completion and end your reply with a line containing only ${COMPLETE}; the harness completes the goal. The user can reopen or clear it.`,
          ].join("\n"),
          input: GoalInput,
          output: Schema.Struct({ status: Schema.String }),
          execute: (input, context) =>
            Effect.gen(function* () {
              const top = yield* root(context.sessionID)
              const cur = fromMetadata(top.metadata)
              const save = (goal: Info | undefined) =>
                sessions.setMetadata({ sessionID: top.id, metadata: goalMetadata(top.metadata, goal) })
              const done = (goal: Info | undefined, msg: string) =>
                save(goal).pipe(Effect.as({ output: { status: goal?.status ?? "none" }, content: msg }))
              if (input.action === "get")
                return {
                  output: { status: cur?.status ?? "none" },
                  content: cur ? describeGoal(cur) : "No goal is set.",
                }
              if (input.action !== "evidence" && top.id !== context.sessionID)
                return yield* new ToolFailure({ message: "Only the top-level session can change the goal." })
              if (input.action === "set") {
                if (!input.text?.trim()) return yield* new ToolFailure({ message: "set needs text" })
                const criteria = (input.criteria ?? []).map((item) => item.trim()).filter(Boolean)
                return yield* done(
                  { text: input.text.trim(), status: "active", ...(criteria.length ? { acceptance: criteria } : {}) },
                  "Goal set.",
                )
              }
              if (!cur) return yield* new ToolFailure({ message: "The session has no goal. Use set first." })
              if (input.action === "clear") return yield* done(undefined, "Goal cleared.")
              if (input.action === "complete") {
                if (!met(cur))
                  return yield* new ToolFailure({
                    message: `Cannot complete the goal. Criteria without met evidence: ${
                      criteria(cur)
                        .filter((item) => item.evidence?.status !== "met")
                        .map((item) => item.text)
                        .join("; ") || "none (add acceptance criteria first)"
                    }`,
                  })
                return yield* done({ ...cur, status: "completed" }, "Goal completed.")
              }
              if (input.action === "accept") {
                if (!input.criterion?.trim()) return yield* new ToolFailure({ message: "accept needs a criterion" })
                return yield* done(
                  { ...cur, acceptance: [...(cur.acceptance ?? []), input.criterion.trim()] },
                  "Acceptance criterion added.",
                )
              }
              if (input.action === "pause") {
                if (cur.status !== "active")
                  return yield* new ToolFailure({ message: `The goal is already ${cur.status}.` })
                return yield* done({ ...cur, status: "paused" }, "Goal paused.")
              }
              if (input.action === "resume") {
                if (cur.status === "active") return yield* new ToolFailure({ message: "The goal is already active." })
                return yield* done({ ...cur, status: "active" }, "Goal resumed.")
              }
              if (!input.criterion || !input.status || !input.evidence)
                return yield* new ToolFailure({ message: "evidence needs criterion, status and evidence" })
              if (!cur.acceptance?.includes(input.criterion))
                return yield* new ToolFailure({
                  message: `Not an acceptance criterion of the goal. Criteria: ${(cur.acceptance ?? []).join(" | ") || "none"}`,
                })
              return yield* done(
                {
                  ...cur,
                  evidence: {
                    ...cur.evidence,
                    [input.criterion]: {
                      status: input.status,
                      evidence: input.evidence,
                      source: context.sessionID,
                      time: Date.now(),
                    },
                  },
                },
                `Recorded: "${input.criterion}" is ${input.status}.`,
              )
            }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
        })
      })
      .pipe(Effect.orDie)

    // Tools that only apply to some sessions stay out of the others' requests.
    yield* ctx.session.hook("context", (event) =>
      Effect.gen(function* () {
        if (!event.tools.team_spawn) return
        const session = yield* sessions.get(event.sessionID)
        if (!session.parentID) return
        delete event.tools.team_spawn
      }).pipe(Effect.catch(() => Effect.void)),
    )
  }),
}
