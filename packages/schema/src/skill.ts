export * as Skill from "./skill.js"

import { Schema } from "effect"
import { DateTimeUtcFromMillis, NonNegativeInt, optional } from "./schema.js"
import { AbsolutePath } from "./schema.js"
import { ephemeral, inventory } from "./event.js"
import { SessionID } from "./session-id.js"

export const ID = Schema.String.pipe(Schema.brand("Skill.ID"))
export type ID = typeof ID.Type

export const Name = Schema.String.pipe(Schema.brand("Skill.Name"))
export type Name = typeof Name.Type

export interface DirectorySource extends Schema.Schema.Type<typeof DirectorySource> {}
export const DirectorySource = Schema.Struct({
  type: Schema.tag("directory"),
  path: AbsolutePath,
}).annotate({ identifier: "Skill.DirectorySource" })

export interface UrlSource extends Schema.Schema.Type<typeof UrlSource> {}
export const UrlSource = Schema.Struct({
  type: Schema.tag("url"),
  url: Schema.String,
}).annotate({ identifier: "Skill.UrlSource" })

export interface Info extends Schema.Schema.Type<typeof Info> {}
export const Info = Schema.Struct({
  id: ID,
  name: Name,
  description: Schema.String.pipe(optional),
  autoinvoke: Schema.Boolean.pipe(optional),
  /** Where the skill came from; on an ID collision project outranks user outranks bundled. */
  scope: Schema.Literals(["bundled", "user", "project"]).pipe(optional),
  path: AbsolutePath,
  content: Schema.String,
}).annotate({ identifier: "Skill.Info" })

/** Who loaded a skill: the agent tool or a user invocation such as a slash command or a mention. */
export const Caller = Schema.Literals(["tool", "user"])
export type Caller = typeof Caller.Type

export interface Usage extends Schema.Schema.Type<typeof Usage> {}
export const Usage = Schema.Struct({
  loads: NonNegativeInt,
  /** Absent until the skill loads at least once; every load overwrites it. */
  lastUsedAt: DateTimeUtcFromMillis.pipe(optional),
  lastSessionID: SessionID.pipe(optional),
  lastCaller: Caller.pipe(optional),
}).annotate({ identifier: "Skill.Usage" })

/** A skill plus its durable usage stats; `usage.loads` is zero for a skill that never loaded. */
export interface ListEntry extends Schema.Schema.Type<typeof ListEntry> {}
export const ListEntry = Schema.Struct({
  ...Info.fields,
  usage: Usage,
}).annotate({ identifier: "Skill.ListEntry" })

export const RootStatus = Schema.Literals(["loaded", "missing", "unreadable", "unavailable"])
export type RootStatus = typeof RootStatus.Type

export interface Root extends Schema.Schema.Type<typeof Root> {}
export const Root = Schema.Struct({
  source: Schema.String,
  type: Schema.Literals(["directory", "url"]),
  status: RootStatus.annotate({
    description:
      "loaded: scanned. missing: the directory does not exist. unreadable: it exists but cannot be scanned. unavailable: a remote index produced no directories.",
  }),
  skills: NonNegativeInt,
}).annotate({ identifier: "Skill.Root", description: "A skill source the server consulted and what it found there." })

const Updated = ephemeral({ type: "skill.updated", schema: {} })
export const Event = { Updated, Definitions: inventory(Updated) }

export interface EmbeddedSource extends Schema.Schema.Type<typeof EmbeddedSource> {}
export const EmbeddedSource = Schema.Struct({
  type: Schema.tag("embedded"),
  skill: Schema.suspend(() => Info),
}).annotate({ identifier: "Skill.EmbeddedSource" })

export type Source = DirectorySource | UrlSource | EmbeddedSource
export const Source = Object.assign(
  Schema.Union([DirectorySource, UrlSource, EmbeddedSource]).pipe(
    Schema.toTaggedUnion("type"),
    Schema.annotate({ identifier: "Skill.Source" }),
  ),
  {
    equals: (a: Source, b: Source) => {
      if (a.type !== b.type) return false
      if (a.type === "directory" && b.type === "directory") return a.path === b.path
      if (a.type === "url" && b.type === "url") return a.url === b.url
      if (a.type === "embedded" && b.type === "embedded") return a.skill.id === b.skill.id
      return false
    },
    key: (source: Source) =>
      source.type === "directory"
        ? `directory:${source.path}`
        : source.type === "url"
          ? `url:${source.url}`
          : `embedded:${source.skill.id}`,
  },
)
