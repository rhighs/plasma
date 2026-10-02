import type { Context } from "@supercode/plugin/effect/plugin"
import { Channel } from "@supercode/schema/channel"
import type { Session } from "@supercode/schema/session"
import { SessionMessage } from "@supercode/schema/session-message"
import { Effect, Schema, Stream } from "effect"
import { ROOMS_REF, ROUND_MAX } from "./room.js"
import { roundTargets } from "./round.js"

/** How much history a round reads; matches core's read window. */
const HISTORY = 50
/** Wake budget per member, mirroring core's `LIMITS.wakesPerHour` so a room cannot spin. */
const WAKES_PER_HOUR = 10
const HOUR = 60 * 60 * 1000

/**
 * Keeps rooms alive from the plugin side: every post on a room channel computes a round and
 * admits one synthetic post to each member it should wake. Core no longer knows about rooms.
 */
export function watchAlive(ctx: Context) {
  const wakes = new Map<Session.ID, number[]>()
  const recent = (target: Session.ID, now: number) => {
    const times = (wakes.get(target) ?? []).filter((time) => time > now - HOUR)
    wakes.set(target, times)
    return times
  }
  // Only a wake that starts an idle Session spends a slot; a running Session steers the post in.
  const allowWake = (target: Session.ID, now: number) =>
    Effect.gen(function* () {
      if (yield* ctx.session.active(target)) return true
      const times = recent(target, now)
      if (times.length >= WAKES_PER_HOUR) return false
      times.push(now)
      return true
    })

  const deliver = (channel: Channel.Info, post: Channel.Post) =>
    Effect.gen(function* () {
      const history = yield* ctx.channel.history({
        sessionID: channel.rootID,
        user: true,
        channelID: channel.id,
        last: HISTORY,
      })
      const members = yield* ctx.channel.memberships({ channelID: channel.id })
      const targets = roundTargets({ members, history, from: post.from, max: ROUND_MAX })
      const now = Date.now()
      yield* Effect.forEach(
        targets,
        (target) =>
          Effect.gen(function* () {
            const wake = yield* allowWake(target, now)
            yield* ctx.session.synthetic({
              sessionID: target,
              id: SessionMessage.ID.make(`msg_${post.id.slice("chp_".length)}_${target}`),
              text: ctx.channel.envelope(channel, post),
              description: `Post in #${channel.name} from ${post.from}`,
              metadata: { source: "channel", channelID: channel.id, postID: post.id, from: post.from },
              ...(wake ? {} : { resume: false }),
            })
          }).pipe(
            Effect.catchCause((cause) =>
              Effect.logWarning("room wake failed", { postID: post.id, target, cause }).pipe(Effect.asVoid),
            ),
          ),
        { discard: true },
      )
    })

  return ctx.event.subscribe().pipe(
    Stream.filter(Schema.is(Channel.Event.Posted)),
    Stream.filter((event) => event.data.channel.ruleRef === ROOMS_REF),
    Stream.runForEach((event) =>
      deliver(event.data.channel, event.data.post).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("room round failed", { postID: event.data.post.id, cause }).pipe(Effect.asVoid),
        ),
      ),
    ),
    Effect.forkScoped({ startImmediately: true }),
  )
}
