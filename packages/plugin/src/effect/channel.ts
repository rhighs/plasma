import type { ChannelApi } from "@supercode/client/effect/api"
import type { Channel } from "@supercode/schema/channel"
import type { Session } from "@supercode/schema/session"
import type { Effect } from "effect"

/**
 * Channel failures surface as structural tagged values, so plugins can handle them
 * without importing Core. The tags mirror `Channel.NotFoundError`/`Channel.RejectedError`.
 */
export type ChannelError =
  | { readonly _tag: "Channel.NotFoundError"; readonly channel: string }
  | { readonly _tag: "Channel.RejectedError"; readonly message: string }

/** Who is acting: the Session itself, or the human on its behalf when `user` is true. */
export interface ChannelScope {
  readonly sessionID: Session.ID
  readonly user?: boolean
}

export interface ChannelCreateInput extends ChannelScope {
  readonly name: string
  readonly topic?: string
  readonly members?: ReadonlyArray<Session.ID>
  /** Opaque plugin-owned marker stored on the channel; core never interprets it. */
  readonly ruleRef?: string
}

export interface ChannelReadInput extends ChannelScope {
  readonly channelID: Channel.ID
  /** Posts after this seq. */
  readonly since?: number
  /** The newest N posts. */
  readonly last?: number
  /** A post and every reply under it. */
  readonly thread?: Channel.PostID
}

export interface ChannelPostInput extends ChannelScope {
  readonly channelID: Channel.ID
  readonly text: string
  readonly replyTo?: Channel.PostID
}

export interface ChannelPostResult {
  readonly post: Channel.Post
  readonly pushed: number
}

export interface ChannelMembership {
  readonly sessionID: Session.ID
  readonly notify: Channel.Notify
}

/**
 * Channels as a plugin sees them: the public HTTP surface plus the in-process reads
 * and membership writes that make room-style behavior possible.
 */
export type ChannelDomain = Omit<ChannelApi<ChannelError>, "create" | "read" | "post"> & {
  /** Creates a channel in the caller's tree; `ruleRef` tags plugin-owned channels. */
  readonly create: (input: ChannelCreateInput) => Effect.Effect<Channel.Info, ChannelError>
  /** Reads unread posts and advances the reader's cursor. */
  readonly read: (input: ChannelReadInput) => Effect.Effect<Channel.Post[], ChannelError>
  /** Posts as the Session, or as the user when `user` is true. */
  readonly post: (input: ChannelPostInput) => Effect.Effect<ChannelPostResult, ChannelError>
  /** A channel by name in the caller's tree; `team` and `tree` are created on first use. */
  readonly resolve: (input: ChannelScope & { readonly name: string }) => Effect.Effect<Channel.Info, ChannelError>
  readonly get: (input: { readonly channelID: Channel.ID }) => Effect.Effect<Channel.Info, ChannelError>
  readonly join: (input: {
    readonly sessionID: Session.ID
    readonly channelID: Channel.ID
  }) => Effect.Effect<void, ChannelError>
  readonly leave: (input: {
    readonly sessionID: Session.ID
    readonly channelID: Channel.ID
  }) => Effect.Effect<void, ChannelError>
  readonly setNotify: (input: {
    readonly sessionID: Session.ID
    readonly channelID: Channel.ID
    readonly notify: Channel.Notify
  }) => Effect.Effect<void, ChannelError>
  readonly setTopic: (
    input: ChannelScope & {
      readonly channelID: Channel.ID
      readonly topic: string
    },
  ) => Effect.Effect<Channel.Info, ChannelError>
  /** The channel's posts without touching any read cursor. */
  readonly history: (input: ChannelReadInput) => Effect.Effect<Channel.Post[], ChannelError>
  /** Channels the Session follows that have unread posts. */
  readonly digest: (input: { readonly sessionID: Session.ID }) => Effect.Effect<Channel.Digest[], ChannelError>
  /** Active member rows, including their notify preference. */
  readonly memberships: (input: {
    readonly channelID: Channel.ID
  }) => Effect.Effect<ReadonlyArray<ChannelMembership>, ChannelError>
  /** Renders a post the way channel pushes do. */
  readonly envelope: (channel: Pick<Channel.Info, "name">, post: Channel.Post) => string
  /** Lowercases and strips the leading `#`. */
  readonly normalize: (name: string) => string
  readonly validName: (name: string) => boolean
}
