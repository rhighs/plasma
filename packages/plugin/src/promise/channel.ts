import type { ChannelApi } from "@supercode/client/promise/api"
import type { Channel } from "@supercode/schema/channel"
import type { Session } from "@supercode/schema/session"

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
  readonly since?: number
  readonly last?: number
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
export type ChannelDomain = Omit<ChannelApi, "create" | "read" | "post"> & {
  /** Creates a channel in the caller's tree; `ruleRef` tags plugin-owned channels. */
  readonly create: (input: ChannelCreateInput) => Promise<Channel.Info>
  /** Reads unread posts and advances the reader's cursor. */
  readonly read: (input: ChannelReadInput) => Promise<Channel.Post[]>
  /** Posts as the Session, or as the user when `user` is true. */
  readonly post: (input: ChannelPostInput) => Promise<ChannelPostResult>
  /** A channel by name in the caller's tree; `team` and `tree` are created on first use. */
  readonly resolve: (input: ChannelScope & { readonly name: string }) => Promise<Channel.Info>
  readonly get: (input: { readonly channelID: Channel.ID }) => Promise<Channel.Info>
  readonly join: (input: { readonly sessionID: Session.ID; readonly channelID: Channel.ID }) => Promise<void>
  readonly leave: (input: { readonly sessionID: Session.ID; readonly channelID: Channel.ID }) => Promise<void>
  readonly setNotify: (input: {
    readonly sessionID: Session.ID
    readonly channelID: Channel.ID
    readonly notify: Channel.Notify
  }) => Promise<void>
  readonly setTopic: (
    input: ChannelScope & {
      readonly channelID: Channel.ID
      readonly topic: string
    },
  ) => Promise<Channel.Info>
  /** The channel's posts without touching any read cursor. */
  readonly history: (input: ChannelReadInput) => Promise<Channel.Post[]>
  /** Channels the Session follows that have unread posts. */
  readonly digest: (input: { readonly sessionID: Session.ID }) => Promise<Channel.Digest[]>
  /** Active member rows, including their notify preference. */
  readonly memberships: (input: { readonly channelID: Channel.ID }) => Promise<ReadonlyArray<ChannelMembership>>
  /** Renders a post the way channel pushes do. */
  readonly envelope: (channel: Pick<Channel.Info, "name">, post: Channel.Post) => string
  /** Lowercases and strips the leading `#`. */
  readonly normalize: (name: string) => string
  readonly validName: (name: string) => boolean
}
