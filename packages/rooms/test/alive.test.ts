import { describe, expect } from "bun:test"
import { Bus } from "@supercode/core/bus"
import { Channel } from "@supercode/core/channel"
import { Form } from "@supercode/core/form"
import { Generate } from "@supercode/core/generate"
import { Location } from "@supercode/core/location"
import { Plugin } from "@supercode/core/plugin"
import { Session } from "@supercode/core/session"
import { SessionEvent } from "@supercode/core/session/event"
import { Effect, Layer } from "effect"
import { effect as RoomsServer } from "../src/server"
import { ROOMS_REF } from "../src/room"
import { testEffect } from "../../core/test/lib/effect"
import { pluginTestLayer } from "../../core/test/plugin/fixture"

const form = Layer.mock(Form.Service, { ask: () => Effect.die("unused form.ask") })
const generate = Layer.succeed(Generate.Service, Generate.Service.of({ text: () => Effect.succeed("") }))

const it = testEffect(pluginTestLayer([Form.node.replace(form), Generate.node.replace(generate)]))

const activate = Effect.gen(function* () {
  const plugins = yield* Plugin.Service
  yield* plugins.activate([{ id: "supercode.rooms", revision: "test", effect: RoomsServer }])
})

const setup = Effect.gen(function* () {
  const location = yield* Location.Service
  const sessions = yield* Session.Service
  const channels = yield* Channel.Service
  const root = yield* sessions.create({ location: Location.Ref.make({ directory: location.directory }) })
  const child = yield* sessions.create({ parentID: root.id, title: "child" })
  const second = yield* sessions.create({ parentID: root.id, title: "second" })
  const room = yield* channels.create({
    sessionID: root.id,
    user: true,
    name: "debate",
    topic: "argue about the parser",
    ruleRef: ROOMS_REF,
    members: [child.id, second.id],
  })
  return { sessions, channels, root, child, second, room }
})

/** Delivered room wakes, counted as synthetic messages; inbox rows are consumed once a turn starts. */
const wakes = (sessions: Session.Interface, sessionID: Session.ID) =>
  sessions
    .messages({ sessionID, order: "asc", type: "synthetic" })
    .pipe(
      Effect.map(
        (messages) =>
          messages.filter(
            (message) => message.type === "synthetic" && (message.description ?? "").startsWith("Post in #debate"),
          ).length,
      ),
    )

/** Room posts still parked in the inbox, waiting for the member's next turn. */
const parked = (sessions: Session.Interface, sessionID: Session.ID) =>
  sessions
    .inbox(sessionID)
    .pipe(
      Effect.map(
        (items) =>
          items.filter(
            (item) =>
              item.type === "synthetic" &&
              item.payload.metadata?.source === "channel" &&
              (item.payload.description ?? "").startsWith("Post in #debate"),
          ).length,
      ),
    )

const waitFor = (read: Effect.Effect<number>, count: number, remaining = 400): Effect.Effect<number> =>
  Effect.gen(function* () {
    const current = yield* read
    if (current >= count) return current
    if (remaining === 0) return yield* Effect.fail(new Error(`Timed out waiting for ${count} room posts`))
    yield* Effect.promise(() => Bun.sleep(5))
    return yield* waitFor(read, count, remaining - 1)
  })

describe("room alive round", () => {
  it.live("the user wakes every member and each voice wakes the ones that have not spoken", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, channels, root, child, second, room } = yield* setup

      yield* channels.post({ sessionID: root.id, user: true, channelID: room.id, text: "the parser is slow — argue" })
      expect(yield* waitFor(wakes(sessions, child.id), 1)).toBe(1)
      expect(yield* waitFor(wakes(sessions, second.id), 1)).toBe(1)

      yield* channels.post({ sessionID: child.id, channelID: room.id, text: "the lexer is the problem" })
      expect(yield* waitFor(wakes(sessions, second.id), 2)).toBe(2)
      expect(yield* wakes(sessions, child.id)).toBe(1)

      // The round ends once every voice has spoken, and the room rests.
      yield* channels.post({ sessionID: second.id, channelID: room.id, text: "I agree, start there" })
      yield* Effect.promise(() => Bun.sleep(50))
      expect(yield* wakes(sessions, child.id)).toBe(1)
      expect(yield* wakes(sessions, second.id)).toBe(2)

      // The user speaks again and a new round opens for every member.
      yield* channels.post({ sessionID: root.id, user: true, channelID: room.id, text: "next topic" })
      expect(yield* waitFor(wakes(sessions, child.id), 2)).toBe(2)
      expect(yield* waitFor(wakes(sessions, second.id), 3)).toBe(3)
    }),
  )

  it.live("parks the post for a member the user stopped instead of restarting its turn", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, channels, root, child, second, room } = yield* setup
      const bus = yield* Bus.Service
      yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })

      yield* channels.post({ sessionID: root.id, user: true, channelID: room.id, text: "the parser is slow — argue" })
      expect(yield* waitFor(wakes(sessions, second.id), 1)).toBe(1)
      expect(yield* waitFor(parked(sessions, child.id), 1)).toBe(1)
      expect(yield* wakes(sessions, child.id)).toBe(0)
    }),
  )

  it.live("wakes a notify-all member with the round instead of only parking the post", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, channels, root, child, second, room } = yield* setup
      yield* channels.setNotify(child.id, room.id, "all")

      yield* channels.post({ sessionID: root.id, user: true, channelID: room.id, text: "the parser is slow — argue" })
      expect(yield* waitFor(wakes(sessions, child.id), 1)).toBe(1)
      expect(yield* waitFor(wakes(sessions, second.id), 1)).toBe(1)
    }),
  )

  it.live("parks a notify-all member the round leaves out", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, channels, child, second, room } = yield* setup
      yield* channels.setNotify(second.id, room.id, "all")

      // The notify-all member speaks first, so the next agent post leaves it out of the round.
      yield* channels.post({ sessionID: second.id, channelID: room.id, text: "opening the debate" })
      expect(yield* waitFor(wakes(sessions, child.id), 1)).toBe(1)
      yield* channels.post({ sessionID: child.id, channelID: room.id, text: "the lexer is the problem" })
      expect(yield* waitFor(parked(sessions, second.id), 1)).toBe(1)
      expect(yield* wakes(sessions, second.id)).toBe(0)
    }),
  )

  it.live("ignores posts on channels that are not rooms", () =>
    Effect.gen(function* () {
      yield* activate
      const { sessions, channels, root, child } = yield* setup
      const plain = yield* channels.create({ sessionID: root.id, user: true, name: "plain", members: [child.id] })
      yield* channels.post({ sessionID: root.id, user: true, channelID: plain.id, text: "hello" })
      yield* Effect.promise(() => Bun.sleep(50))
      expect(yield* wakes(sessions, child.id)).toBe(0)
    }),
  )
})
