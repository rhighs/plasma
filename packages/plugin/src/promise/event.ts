import type { EventApi } from "@supercode/client/promise/api"

export interface EventDomain extends Pick<EventApi, "subscribe"> {}
