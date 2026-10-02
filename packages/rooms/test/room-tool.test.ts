import { describe, expect } from "bun:test"
import { Agent } from "@supercode/core/agent"
import { Bus } from "@supercode/core/bus"
import { Channel } from "@supercode/core/channel"
import { Form } from "@supercode/core/form"
import { Generate } from "@supercode/core/generate"
import { Location } from "@supercode/core/location"
import { Plugin } from "@supercode/core/plugin"
import { Session } from "@supercode/core/session"
import { Tool } from "@supercode/core/tool"
import { Effect, Layer, Stream } from "effect"
import { effect as RoomsServer } from "../src/server"
import { ROOMS_REF } from "../src/room"
import { testEffect } from "../../core/test/lib/effect"
import { executeTool, toolIdentity } from "../../core/test/lib/tool"
import { pluginTestLayer } from "../../core/test/plugin/fixture"

const PROPOSAL = '{"agents":[{"name":"planner","agent":"general","focus":"plans the rewrite"}]}'

let formInput: Form.CreateInput | undefined
let formAnswer: Form.TerminalState = { status: "answered", answer: { agents: ["planner"] } }

const form = Layer.mock(Form.Service, {
  ask: (input) =>
    Effect.sync(() => {
      formInput = input
    }).pipe(Effect.as(formAnswer)),
})

const generate = Layer.succeed(
  Generate.Service,
  Generate.Service.of({ text: () => Effect.succeed(PROPOSAL) }),
)

const it = testEffect(pluginTestLayer([Form.node.replace(form), Generate.node.replace(generate)]))

const capturedForm = (): Form.CreateInput | undefined => formInput

const activate = Effect.gen(function* () {
  const plugins = yield* Plugin.Service
  yield* plugins.activate([{ id: "supercode.rooms", revision: "test", effect: RoomsServer }])
})

const setup = Effect.gen(function* () {
  const agents = yield* Agent.Service
  yield* agents.transform((editor) => {
    editor.update(Agent.ID.make("general"), (item) => {
      item.name = Agent.Name.make("General")
      item.description = "General-purpose agent for multi-step tasks."
      item.mode = "subagent"
    })
    editor.update(Agent.ID.make("planner"), (item) => {
      item.name = Agent.Name.make("Planner")
      item.description = "Read-only planner."
      item.mode = "subagent"
      item.permissions.push({ action: "*", resource: "*", effect: "deny" })
    })
  })
  const location = yield* Location.Service
  const sessions = yield* Session.Service
  const session = yield* sessions.create({ location: Location.Ref.make({ directory: location.directory }) })
  const registry = yield* Tool.Service
  let n = 0
  const run = (sessionID: Session.ID, name: string, input: Record<string, unknown>) =>
    executeTool(registry, {
      sessionID,
      ...toolIdentity,
      call: { type: "tool-call", id: `call-${name}-${n++}`, name, input },
    })
  return { sessions, session, run }
})

const roomOf = (sessionID: Session.ID, name: string) =>
  Effect.gen(function* () {
    const channels = yield* Channel.Service
    const list = yield* channels.list({ sessionID })
    return list.find((item) => item.channel.name === name)?.channel
  })

describe("room tool", () => {
  it.live("proposes a roster, confirms it with the user, and opens the room with introductions", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, session, run } = yield* setup
      formInput = undefined
      formAnswer = { status: "answered", answer: { agents: ["planner"] } }
      const seen: Channel.Info[] = []
      yield* (yield* Bus.Service)
        .subscribe(Channel.Event.Created)
        .pipe(
          Stream.runForEach((event) =>
            Effect.sync(() => {
              seen.push(event.data.channel)
            }),
          ),
          Effect.forkScoped({ startImmediately: true }),
        )
      yield* Effect.yieldNow

      const result = yield* run(session.id, "room", {
        title: "Parser rewrite",
        description: "Rewrite the parser",
        problem: "The parser is slow.",
      })

      const waitForEvent = (remaining = 200): Effect.Effect<void> =>
        Effect.gen(function* () {
          if (seen.length > 0) return
          if (remaining === 0) return yield* Effect.fail(new Error("no channel.created event was observed"))
          yield* Effect.promise(() => Bun.sleep(5))
          return yield* waitForEvent(remaining - 1)
        })
      yield* waitForEvent()

      expect(result.status).toBe("completed")
      expect(result.output).toMatchObject({ status: "created", room: "parser-rewrite" })
      expect(capturedForm()?.title).toBe("Room: Parser rewrite")
      expect(capturedForm()?.metadata?.message).toContain("planner (general): plans the rewrite")
      expect(capturedForm()?.fields[0]).toMatchObject({
        key: "agents",
        type: "multiselect",
        required: true,
        minItems: 1,
      })

      expect(seen[0]).toMatchObject({ name: "parser-rewrite", rule: "static", ruleRef: ROOMS_REF })

      const channels = yield* Channel.Service
      const room = yield* roomOf(session.id, "parser-rewrite")
      expect(room).toBeDefined()
      expect(room!.rule).toBe("static")
      expect(room!.ruleRef).toBe(ROOMS_REF)
      expect(
        (yield* channels.read({ sessionID: session.id, channelID: room!.id, last: 10 })).map((post) => post.text),
      ).toEqual(["The parser is slow."])
      // The organizer session is not a voice in the room; the cast is.
      expect(yield* channels.members(room!.id)).not.toContain(session.id)

      expect(result.output.members).toHaveLength(1)
      const member = result.output.members[0] as { sessionID: Session.ID; name: string; agent: string }
      expect(member).toMatchObject({ name: "planner", agent: "general" })
      expect((yield* sessions.get(member.sessionID)).title).toBe("planner")
      expect(yield* channels.members(room!.id)).toContain(member.sessionID)
    }),
  )

  it.live("spawns exactly the members the user keeps in the roster", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, session, run } = yield* setup
      formInput = undefined
      formAnswer = { status: "answered", answer: { agents: ["reviewer"] } }

      const result = yield* run(session.id, "room", {
        title: "Parser rewrite",
        description: "Rewrite the parser",
        agents: [
          { name: "planner", agent: "general", focus: "plans the rewrite" },
          { name: "reviewer", agent: "general", focus: "checks the result" },
        ],
      })

      expect(result.output).toMatchObject({ status: "created", room: "parser-rewrite" })
      expect(capturedForm()?.fields[0]).toMatchObject({
        options: [{ value: "planner" }, { value: "reviewer" }],
      })
      expect(result.output.members).toHaveLength(1)
      const member = result.output.members[0] as { sessionID: Session.ID; name: string }
      expect(member.name).toBe("reviewer")
      expect((yield* sessions.get(member.sessionID)).title).toBe("reviewer")
    }),
  )

  it.live("creates nothing when the user dismisses the roster", () =>
    Effect.gen(function* () {
      yield* activate
      const { session, run } = yield* setup
      formInput = undefined
      formAnswer = { status: "cancelled" }

      const result = yield* run(session.id, "room", { title: "Parser rewrite", description: "Rewrite the parser" })

      expect(result.output).toMatchObject({ status: "cancelled", members: [] })
      expect(yield* roomOf(session.id, "parser-rewrite")).toBeUndefined()
    }),
  )

  it.live("refuses a room from a child session and a roster nobody can join", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, session, run } = yield* setup
      const child = yield* sessions.create({ parentID: session.id, title: "child" })

      const denied = yield* run(child.id, "room", { title: "Parser rewrite", description: "Rewrite the parser" })
      expect(denied).toMatchObject({
        status: "error",
        error: { message: "Only the top-level session can create a room." },
      })

      const refused = yield* run(session.id, "room", {
        title: "Parser rewrite",
        description: "Rewrite the parser",
        agents: [{ name: "planner", agent: "planner" }],
      })
      expect(refused.status).toBe("error")
      expect(refused.error?.message).toContain("cannot join a room")
      expect(refused.error?.message).toContain("Available subagent types: general")
    }),
  )
})
