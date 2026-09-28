export * as ConfigHooks from "./hooks.js"

import { Schema } from "effect"
import { PositiveInt, optional } from "../schema.js"

export const Event = Schema.Literals([
  "WorkflowStart",
  "WorkflowStop",
  "TaskCreated",
  "TaskStarted",
  "TaskCompleted",
  "TaskFailed",
  "BeforeTool",
  "AfterTool",
  "ToolFailed",
  "BeforeModel",
  "AfterModel",
  "BeforeCompact",
  "AfterCompact",
  "AgentIdle",
])
export type Event = typeof Event.Type

export const Handler = Schema.Struct({
  command: Schema.Trim.pipe(Schema.check(Schema.isNonEmpty())).annotate({
    description:
      "Shell command run with the event as JSON on stdin. A command starting with `supercode ` runs this supercode binary. Exit 0 continues (stdout may be JSON with `decision: \"block\"`, `reason` and `context`); exit 2 blocks with stderr as the reason; any other exit is reported and ignored.",
  }),
  matcher: Schema.String.pipe(optional).annotate({
    description:
      "Tool, agent or workflow name this hook applies to: an exact name, names separated by `|`, or a regular expression. Omit to match everything.",
  }),
  timeout: PositiveInt.pipe(optional).annotate({
    description: "Milliseconds before the command is killed and treated as failed. Defaults to 30000.",
  }),
}).annotate({ identifier: "Config.Hooks.Handler" })
export interface Handler extends Schema.Schema.Type<typeof Handler> {}

const handlers = Schema.Array(Handler).pipe(optional)

export const Info = Schema.Struct(
  Object.fromEntries(Event.literals.map((event) => [event, handlers])) as Record<Event, typeof handlers>,
).annotate({ identifier: "Config.Hooks" })
export type Info = typeof Info.Type
