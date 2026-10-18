export * as DurableEventManifest from "./durable-event-manifest.js"

import { Event } from "./event.js"
import { Harness } from "./harness.js"
import { Worktree } from "./worktree.js"
import { SessionEvent } from "./session-event.js"

export const Durable = Event.durableMap([
  ...SessionEvent.DurableDefinitions,
  ...Harness.Event.DurableDefinitions,
  Worktree.Event.Resolved,
])
