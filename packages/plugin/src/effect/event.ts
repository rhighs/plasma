import type { EventApi } from "@supercode/client/effect/api"

export interface EventDomain extends Pick<EventApi<unknown>, "subscribe"> {}
