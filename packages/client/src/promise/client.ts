export * as Supercode from "./client.js"

import { SharedEvents } from "../shared-events.js"
import { Supercode } from "./generated/index.js"
import type { ClientOptions } from "./generated/client.js"
import { makeRpc } from "./rpc.js"

export type { ClientOptions, RequestOptions } from "./generated/client.js"

export function make(options: ClientOptions) {
  const raw = Supercode.make(options)
  const events = SharedEvents.make((signal, onActivity, onOversized) =>
    raw.event.subscribe({ signal, onActivity, onOversized }),
  )
  return {
    ...raw,
    rpc: Object.assign(makeRpc(raw, events), raw.rpc),
    event: events,
  }
}
