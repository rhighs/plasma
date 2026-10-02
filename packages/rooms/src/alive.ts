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
  // A running Session steers the post in; a stopped Session only parks it instead of restarting
  // the turn the user just interrupted; otherwise an idle Session spends one wake slot.
  const allowWake = (target: Session.ID, now: number) =>
    Effect.gen(function* () {
      if (yield* ctx.session.active(target)) return true
      const stopped = yield* ctx.session
        .get({ sessionID: target })
        .pipe(
          Effect.map((session) => session.outcome === "interrupted"),
          Effect.orElseSucceed(() => true),
        )
      if (stopped) return false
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
      const selected = roundTargets({ members, history, from: post.from, max: ROUND_MAX })
      const round = new Set(selected)
      const targets = [
        ...selected.map((sessionID) => ({ sessionID, wake: true })),
        // Core leaves ambient `notify: "all"` delivery on a rule-owned channel to its rule, so the
        // plugin still parks the post for members the round left out.
        ...members
          .filter(
            (member) => member.notify === "all" && member.sessionID !== post.from && !round.has(member.sessionID),
          )
          .map((member) => ({ sessionID: member.sessionID, wake: false })),
      ]
      const now = Date.now()
      yield* Effect.forEach(
        targets,
        ({ sessionID: target, wake: woken }) =>
          Effect.gen(function* () {
            const wake = woken && (yield* allowWake(target, now))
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
