import { ToolFailure } from "@plasma/ai"
import type { Context } from "@plasma/plugin/effect/plugin"
import { Effect, Option, Schema } from "effect"
import { ROOMS_REF, memberHandle, roomIntro, roomSlug, validRoster, type RoomMember } from "./room.js"

const RoomMemberInput = Schema.Struct({
  name: Schema.String.annotate({
    description: 'The handle this member is addressed by in the room, like "planner" or "reviewer".',
  }),
  agent: Schema.optionalKey(Schema.String).annotate({
    description: "The agent that runs this member; defaults to the agent creating the room.",
  }),
  focus: Schema.optionalKey(Schema.String).annotate({ description: "One line on what this member owns." }),
})

const RoomInput = Schema.Struct({
  title: Schema.String.annotate({ description: 'The room\'s title: a few words, like "Parser rewrite".' }),
  description: Schema.String.annotate({
    description: "One line on what the room is for; it becomes the room's topic.",
  }),
  problem: Schema.optionalKey(Schema.String).annotate({
    description: "The full problem or brief, posted as the room's first message; defaults to the description.",
  }),
  agents: Schema.optionalKey(Schema.Array(RoomMemberInput)).annotate({
    description:
      "The members to propose, 2 to 4. Omit to let the harness propose a roster from the description. The user confirms the roster before anything is spawned.",
  }),
})

const RoomOutput = Schema.Struct({
  status: Schema.Literals(["created", "cancelled"]),
  room: Schema.optionalKey(Schema.String),
  members: Schema.Array(Schema.Struct({ name: Schema.String, agent: Schema.String, sessionID: Schema.String })),
})

const RoomProposal = Schema.Struct({
  agents: Schema.Array(
    Schema.Struct({
      name: Schema.String,
      agent: Schema.optionalKey(Schema.String),
      focus: Schema.optionalKey(Schema.String),
    }),
  ),
})

const decodeRoomProposal = Schema.decodeUnknownOption(Schema.fromJsonString(RoomProposal))

/** Models wrap JSON in prose or fences; take the outermost object. */
const parseRoomProposal = (text: string): ReadonlyArray<{ name: string; agent?: string; focus?: string }> => {
  const start = text.indexOf("{")
  const end = text.lastIndexOf("}")
  if (start === -1 || end <= start) return []
  return Option.getOrUndefined(decodeRoomProposal(text.slice(start, end + 1)))?.agents ?? []
}

const failure = (error: unknown) => {
  if (error && typeof error === "object" && "_tag" in error) {
    const tag = error._tag
    if (tag === "Channel.NotFoundError" && "channel" in error)
      return new ToolFailure({ message: `Channel not found: ${String(error.channel)}` })
    if ((tag === "Channel.RejectedError" || tag === "Form.InvalidFormError") && "message" in error)
      return new ToolFailure({ message: String(error.message) })
    if (tag === "Form.AlreadyExistsError" && "id" in error)
      return new ToolFailure({ message: `Form already exists: ${String(error.id)}` })
  }
  return new ToolFailure({ message: error instanceof Error ? error.message : String(error), error })
}

export function registerRoomTool(ctx: Context) {
  return Effect.gen(function* () {
    yield* ctx.tool.transform((editor) => {
      editor.add({
        name: "room",
        options: { codemode: false, permission: "room" },
        description: [
          "Create a room: a group chat between the user and a set of agents working one problem, with a title and a description. Use it when the user asks for a room, or when several agents should talk with the user in one place instead of N separate sessions.",
          "The harness proposes the roster (or you pass agents), the user confirms who joins, and every member introduces itself in the room. The room opens in the user's UI automatically.",
          "Rooms are chats, not reports: everyone writes one or two short sentences per message.",
        ].join("\n"),
        input: RoomInput,
        output: RoomOutput,
        execute: (input, context) =>
          Effect.gen(function* () {
            const session = yield* ctx.session.get({ sessionID: context.sessionID })
            if (session.parentID)
              return yield* new ToolFailure({ message: "Only the top-level session can create a room." })
            const title = input.title.trim()
            const description = input.description.trim()
            if (!title || !description)
              return yield* new ToolFailure({ message: "room needs a title and a description" })
            const name = roomSlug(title)
            if (!ctx.channel.validName(name))
              return yield* new ToolFailure({
                message: `The title "${input.title}" does not make a usable room name; use letters, digits, ".", "_" or "-".`,
              })
            const available = (yield* ctx.agent.list()).data.filter(
              (agent) =>
                (agent.mode !== "primary" || agent.id === context.agent) &&
                !agent.hidden &&
                ctx.permission.evaluate("channel", "*", agent.permissions).effect !== "deny",
            )
            const proposed = input.agents?.length
              ? input.agents
              : yield* proposeRoom(ctx, {
                  title,
                  description,
                  ...(input.problem ? { problem: input.problem } : {}),
                  available: available.map((agent) => ({ id: agent.id, description: agent.description })),
                })
            const roster = validRoster(proposed, available, context.agent)
            if (roster.members.length === 0)
              return yield* new ToolFailure({
                message: `No usable members. ${roster.refused.join(" ")} Available subagent types: ${available.map((agent) => agent.id).join(", ")}.`,
              })
            const state = yield* ctx.form.ask({
              sessionID: context.sessionID,
              title: `Room: ${title}`,
              metadata: {
                kind: "room",
                message: [
                  `#${name} — ${title}`,
                  description,
                  "",
                  "Proposed members:",
                  ...roster.members.map(
                    (member) => `- ${member.name} (${member.agent})${member.focus ? `: ${member.focus}` : ""}`,
                  ),
                ].join("\n"),
              },
              fields: [
                {
                  key: "agents",
                  title: "Members",
                  description: "Who joins the room. Uncheck to remove, or type a name to add one.",
                  type: "multiselect",
                  required: true,
                  minItems: 1,
                  custom: true,
                  options: roster.members.map((member) => ({
                    value: member.name,
                    label: member.name,
                    description: `${member.agent}${member.focus ? ` — ${member.focus}` : ""}`,
                  })),
                },
              ],
            })
            if (state.status !== "answered")
              return {
                output: { status: "cancelled" as const, members: [] },
                content: "Room creation was dismissed; no room was created and no agents were spawned.",
              }
            const answer = state.answer.agents
            const picked = Array.isArray(answer) ? answer : typeof answer === "string" ? [answer] : []
            const accepted = picked.flatMap((value): RoomMember[] => {
              const member = roster.members.find((item) => item.name === value)
              if (member) return [member]
              const custom = memberHandle(value)
              if (custom.length === 0) return []
              return [{ name: custom, agent: available.find((agent) => agent.id === value)?.id ?? context.agent }]
            })
            if (accepted.length === 0)
              return {
                output: { status: "cancelled" as const, members: [] },
                content: "No members were selected; no room was created.",
              }
            const room = yield* ctx.channel.create({
              sessionID: context.sessionID,
              user: true,
              name,
              topic: description,
              ruleRef: ROOMS_REF,
            })
            yield* ctx.channel.post({
              sessionID: context.sessionID,
              user: true,
              channelID: room.id,
              text: input.problem?.trim() || description,
            })
            const started = yield* Effect.forEach(accepted, (member) =>
              Effect.gen(function* () {
                const launched = yield* ctx.session.spawn({
                  parentID: context.sessionID,
                  title: member.name,
                  agent: member.agent,
                  prompt: roomIntro({ room: name, title, description, member }),
                })
                yield* ctx.channel.join({ sessionID: launched.sessionID, channelID: room.id })
                return {
                  ok: true as const,
                  member: { name: member.name, agent: member.agent, sessionID: launched.sessionID },
                }
              }).pipe(
                Effect.catch((error) =>
                  Effect.succeed({
                    ok: false as const,
                    name: member.name,
                    message: error instanceof Error ? error.message : String(error),
                  }),
                ),
              ),
            )
            const members = started.flatMap((item) => (item.ok ? [item.member] : []))
            const failed = started.flatMap((item) => (item.ok ? [] : [`${item.name} (${item.message})`]))
            return {
              output: { status: "created" as const, room: name, members },
              content: [
                `Created room #${name} with ${members.length} member(s): ${members.map((member) => `${member.name} (${member.agent})`).join(", ")}.`,
                ...(failed.length ? [`Could not start: ${failed.join(", ")}.`] : []),
                "They will introduce themselves in the room.",
              ].join(" "),
            }
          }).pipe(Effect.mapError((error) => (error instanceof ToolFailure ? error : failure(error)))),
      })
    })

    yield* ctx.command.transform((editor) => {
      editor.add({
        name: "room",
        description: "Open a room: a group chat between you and a set of agents working one problem",
        execute: (input) =>
          ctx.session
            .prompt({
              ...input.prompt,
              sessionID: input.sessionID,
              text: [
                "Open a room for the user with the room tool.",
                "Pass a short title, a one-line description, and the full problem as `problem`.",
                "If the user named members or roles, propose them as `agents`; otherwise leave the roster to the harness.",
                ...(input.prompt.text.trim() ? ["", "The user's brief:", input.prompt.text] : []),
              ].join("\n"),
              delivery: input.delivery,
            })
            .pipe(Effect.asVoid),
      })
    })

    // The room tool only applies to top-level sessions; children never create rooms.
    yield* ctx.session.hook("context", (event) =>
      Effect.gen(function* () {
        if (!event.tools.room) return
        const session = yield* ctx.session.get({ sessionID: event.sessionID })
        if (!session.parentID) return
        delete event.tools.room
      }).pipe(Effect.catch(() => Effect.void)),
    )
  })
}

function proposeRoom(
  ctx: Context,
  input: {
    readonly title: string
    readonly description: string
    readonly problem?: string
    readonly available: ReadonlyArray<{ readonly id: string; readonly description?: string }>
  },
) {
  return ctx.generate
    .text({
      prompt: [
        "Choose the members of a chat room.",
        `Title: ${input.title}`,
        `Purpose: ${input.description}`,
        ...(input.problem ? [`Problem: ${input.problem}`] : []),
        "",
        "Available agents (only these can join the room):",
        ...input.available.map((agent) => `- ${agent.id}: ${agent.description ?? "no description"}`),
        "",
        "Pick 2 to 4 members that cover the problem. Each needs a short lowercase handle (name), one available agent (agent), and a one-line focus.",
        'Reply with JSON only: {"agents":[{"name":"planner","agent":"<agent id>","focus":"what they own"}]}',
      ].join("\n"),
    })
    .pipe(
      Effect.map((result) => parseRoomProposal(result.text)),
      Effect.orElseSucceed(() => []),
    )
}
